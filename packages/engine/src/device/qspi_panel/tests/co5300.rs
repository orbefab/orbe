//! The CO5300: what it has of its own, and what a picture on its glass shows.

use super::*;
use crate::device::qspi_panel::glass;
use crate::device::qspi_panel::model::co5300::{
    ALLPON, Co5300, DSTBON, HBM, PAGE, SPIMODE, WRCTRLD, WRDISBV,
};
use crate::device::qspi_panel::model::{BGR, INVON, Window};
use crate::display::{self, Flags};

const GLASS_SIDE: usize = 466;
/// The start every library sends in its own order: SPI writes open, brightness on and full, awake
/// and on, with 16 bits a pixel.
const START: &[&[u8]] = &[
    &[PAGE, 0x00],
    &[SPIMODE, 0x80],
    &[COLMOD, 0x55],
    &[WRCTRLD, 0x20],
    &[WRDISBV, 0xff],
    &[SLPOUT],
    &[DISPON],
];

/// A chip out of reset behind a 466 by 466 glass at column 6, which took `list`.
fn sent(list: &[&[u8]]) -> Harness<Co5300> {
    on_glass(&[], list)
}

fn on_glass(settings: &[&[u8]], list: &[&[u8]]) -> Harness<Co5300> {
    let mut core = Harness::with_window(
        settings,
        Window {
            x0: 6,
            y0: 0,
            x1: 471,
            y1: 465,
        },
    );
    core.input(Time::ZERO, RUNNING);
    core.send(1, list);
    core
}

impl Harness<Co5300> {
    /// `pixels` to the window from `x` and `y`, `width` columns and `height` rows.
    fn draw(&mut self, at: u64, [x, y, width, height]: [u16; 4], pixels: &[u8]) {
        let span = |start: u16, size: u16| {
            let [a, b] = start.to_be_bytes();
            let [c, d] = (start + size - 1).to_be_bytes();
            [a, b, c, d]
        };
        self.take(
            Time::from_ps(at),
            &[
                write(0x02, CASET, &span(x, width)),
                write(0x02, RASET, &span(y, height)),
                write(0x32, RAMWR, pixels),
            ],
        );
    }

    fn state(&self) -> display::Panel {
        let shown = self.panel();
        display::Panel {
            kind: "co5300",
            width: GLASS_SIDE as u16,
            height: GLASS_SIDE as u16,
            format: "rgb888",
            flags: Flags {
                display_on: shown.on,
                inverted: shown.inverted,
                reset: shown.reset,
                sleep: shown.asleep,
            },
            settings: shown.settings,
            registers: shown.registers.into(),
            brightness: None,
        }
    }

    /// Red, green and blue at column `x` and row `y` of the glass.
    fn seen(&self, x: usize, y: usize) -> [u8; 3] {
        let pixels = glass(&self.state(), &self.image());
        let at = (y * GLASS_SIDE + x) * 4;
        pixels[at..at + 3].try_into().unwrap()
    }

    fn light(&self) -> f64 {
        display::light(&self.state(), None)
    }

    fn told(&self) -> (Vec<ProtocolRule>, Vec<Feature>) {
        let rules = self.broke_rules().map(|(rule, _)| rule).collect();
        let features = self.unmodeled().into_iter().map(|(feature, _)| feature);
        (rules, features.collect())
    }
}

const NOTHING: (Vec<ProtocolRule>, Vec<Feature>) = (Vec::new(), Vec::new());

#[test]
fn each_pixel_format_shows_its_colour() {
    // Orange in 16, 18 and 24 bits a pixel. A channel's top bits repeat below it.
    for (colmod, pixel, colour) in [
        (0x55, &[0xfc, 0x00][..], [255, 130, 0]),
        (0x66, &[0xfc, 0x83, 0x00], [255, 130, 0]),
        (0x77, &[0xff, 0x82, 0x01], [255, 130, 1]),
        // Bit 7 takes the format from the high bits, and bit 3 is not used (pp. 135 and 176).
        (0xd7, &[0xf8, 0x00], [255, 0, 0]),
        (0xf5, &[0xff, 0x82, 0x01], [255, 130, 1]),
        (0x7d, &[0xfc, 0x00], [255, 130, 0]),
    ] {
        let mut core = sent(START);
        core.send(2, &[&[COLMOD, colmod]]);
        core.draw(3, [206, 200, 2, 2], &pixel.repeat(4));
        for (x, y) in [(200, 200), (201, 200), (200, 201), (201, 201)] {
            assert_eq!(core.seen(x, y), colour, "{colmod:#x} at {x}, {y}");
        }
        assert_eq!(core.seen(202, 200), [0; 3], "{colmod:#x}");
        assert_eq!(core.told(), NOTHING, "{colmod:#x}");
    }
    let mut eight = sent(START);
    eight.send(2, &[&[COLMOD, 0x22]]);
    eight.draw(3, [206, 200, 2, 2], &[0xff; 4]);
    assert_eq!(eight.told(), (vec![], vec![Feature::PixelFormat]));
    assert_eq!(eight.seen(200, 200), [0; 3]);
}

/// The opcode picks the lanes of the word and of the pixels (p. 20). A register command comes
/// under 0x02 alone.
#[test]
fn each_write_opcode_carries_pixels_and_one_carries_registers() {
    for (opcode, word, lanes) in [
        (0x02, Lanes::One, Lanes::One),
        (0x72, Lanes::One, Lanes::Two),
        (0x52, Lanes::Two, Lanes::Two),
        (0x32, Lanes::One, Lanes::Four),
        (0x12, Lanes::Four, Lanes::Four),
    ] {
        let row = |command: u8, data: &[u8]| {
            let phases = [(8, opcode), (24, u32::from(command) << 8)];
            let mut row = spi(&phases, data, lanes, Cs::Released);
            if let RecordKind::Spi { spi, .. } = &mut row.record.kind {
                spi.phases[1].lanes = word;
            }
            row
        };
        let mut core = sent(START);
        let square = [0, 206, 0, 207];
        core.send(
            2,
            &[
                &[&[CASET][..], &square].concat(),
                &[&[RASET][..], &square].concat(),
            ],
        );
        core.take(Time::from_ps(3), &[row(RAMWR, &[0xf8, 0, 0x07, 0xe0])]);
        assert_eq!(core.seen(200, 206), [255, 0, 0], "{opcode:#x}");
        assert_eq!(core.seen(201, 206), [0, 255, 0], "{opcode:#x}");
        assert_eq!(core.told(), NOTHING, "{opcode:#x}");
        core.take(Time::from_ps(4), &[row(DISPOFF, &[])]);
        assert_eq!(core.panel().on, opcode != 0x02, "{opcode:#x}");
        let rules = if opcode == 0x02 { 0 } else { 1 };
        assert_eq!(core.broke_rules().count(), rules, "{opcode:#x}");
    }
    let mut core = sent(START);
    core.take(Time::from_ps(4), &[write(0x03, 0x04, &[])]);
    assert_eq!(core.told(), (vec![], vec![Feature::Read]));
}

/// 7.5.21 and 7.5.22: a window's start and its size divide by 2.
#[test]
fn an_odd_window_is_drawn_where_it_was_sent_and_warns() {
    for area in [
        [207, 200, 2, 2],
        [206, 201, 2, 2],
        [206, 200, 1, 2],
        [206, 200, 2, 1],
    ] {
        let mut core = sent(START);
        let [x, y, width, height] = area;
        core.draw(2, area, &[0xff; 2].repeat(usize::from(width * height)));
        assert_eq!(
            core.told(),
            (vec![ProtocolRule::OddWindow], vec![]),
            "{area:?}"
        );
        assert_eq!(
            core.seen(usize::from(x) - 6, usize::from(y)),
            [255; 3],
            "{area:?}"
        );
    }
    let mut core = sent(START);
    core.draw(2, [6, 0, 466, 466], &[0xff; 466 * 466 * 2]);
    core.draw(3, [478, 478, 2, 2], &[0xff; 8]);
    assert_eq!(core.told(), NOTHING);
    core.send(4, &[&[CASET, 0, 0, 1, 0xe0]]);
    assert_eq!(
        core.told(),
        (vec![ProtocolRule::Command], vec![]),
        "past column 479"
    );
}

/// 7.5.57: a reset leaves the frame memory closed to the SPI bus.
#[test]
fn pixels_before_the_memory_opens_show_nothing() {
    let mut core = sent(&[]);
    core.send(
        2,
        &[&[COLMOD, 0x55], &[SLPOUT], &[DISPON], &[WRDISBV, 0xff]],
    );
    core.draw(3, [206, 200, 2, 2], &[0xff; 8]);
    assert_eq!(core.told(), (vec![ProtocolRule::MemoryClosed], vec![]));
    assert_eq!(core.seen(200, 200), [0; 3]);
    core.send(4, &[&[SPIMODE, 0x80]]);
    core.draw(5, [206, 200, 2, 2], &[0xff; 8]);
    assert_eq!(core.seen(200, 200), [255; 3]);
}

/// 7.5.38: 0 gives no light, and each step past it one more part of 256.
#[test]
fn the_brightness_command_sets_the_light() {
    let mut core = sent(&[]);
    assert_eq!(core.light(), 0.0, "dark after a reset");
    for (value, light) in [(0xff, 1.0), (0x7f, 0.5), (1, 2.0 / 256.0), (0, 0.0)] {
        core.send(2, &[&[WRDISBV, value]]);
        assert_eq!(core.light(), light, "{value}");
    }
    assert_eq!(core.told(), NOTHING);
}

#[test]
fn sleep_and_display_off_show_black_and_give_the_picture_back() {
    let mut core = sent(START);
    core.draw(2, [206, 200, 2, 2], &[0xff; 8]);
    for (dark, lit) in [(SLPIN, SLPOUT), (DISPOFF, DISPON)] {
        core.send(3, &[&[dark]]);
        assert_eq!(core.seen(200, 200), [0; 3], "{dark:#x}");
        core.send(4, &[&[lit]]);
        assert_eq!(core.seen(200, 200), [255; 3], "{lit:#x}");
    }
    assert_eq!(core.told(), NOTHING);
}

/// 7.5.37: deep standby loses the picture and takes no command until a reset on `RST`.
#[test]
fn only_the_reset_pin_ends_deep_standby() {
    let mut core = sent(START);
    core.draw(2, [206, 200, 2, 2], &[0xff; 8]);
    core.send(3, &[&[SLPIN], &[DSTBON, 1]]);
    assert_eq!(core.told(), NOTHING);
    core.send(4, &[&[SLPOUT]]);
    assert!(core.panel().asleep);
    assert_eq!(core.told(), (vec![ProtocolRule::Command], vec![]));
    core.input(Time::from_ps(5), IN_RESET);
    core.input(Time::from_ps(6), RUNNING);
    core.send(7, START);
    assert!(!core.panel().asleep);
    assert_eq!(core.seen(200, 200), [0; 3], "the picture is gone");
    core.draw(8, [206, 200, 2, 2], &[0xff; 8]);
    assert_eq!(core.seen(200, 200), [255; 3]);
}

/// Either reset takes the pixel format, the window and the brightness back, where an ST77916's
/// `SWRESET` keeps the first (7.5.21, 7.5.29 and 7.5.32).
#[test]
fn a_reset_in_the_middle_of_a_picture_starts_the_chip_over() {
    let resets: [fn(&mut Harness<Co5300>); 2] = [
        |core| {
            core.input(Time::from_ps(4), IN_RESET);
            core.input(Time::from_ps(5), RUNNING);
        },
        |core| core.send(5, &[&[SWRESET]]),
    ];
    for (k, reset) in resets.into_iter().enumerate() {
        let mut core = sent(START);
        core.send(
            2,
            &[
                &[MADCTL, BGR],
                &[CASET, 0, 206, 0, 207],
                &[RASET, 0, 200, 0, 201],
            ],
        );
        let mut half = write(0x32, RAMWR, &[0xff, 0xff, 0xff]);
        if let RecordKind::Spi { spi, .. } = &mut half.record.kind {
            spi.cs = if k == 0 { Cs::Held } else { Cs::Released };
        }
        core.take(Time::from_ps(3), &[half]);
        reset(&mut core);
        let shown = core.panel();
        let settings = ["madctl", "colmod", "dbv"].map(|name| shown.settings.get(name));
        assert_eq!(settings, [Some(0), Some(0x77), Some(0)], "case {k}");
        assert!(shown.asleep && !shown.on, "case {k}");
        core.send(6, START);
        core.draw(7, [206, 200, 2, 2], &[0xf8, 0].repeat(4));
        assert_eq!(core.seen(200, 200), [255, 0, 0], "case {k}");
        assert_eq!(core.told(), NOTHING, "case {k}");
    }
}

#[test]
fn te_pulses_from_teon_to_teoff_while_awake() {
    let mut core = sent(START);
    assert_eq!(core.tearing(3 * RISE_PS), [], "off after a reset");
    let on = 3 * RISE_PS;
    core.take(Time::from_ps(on), &[write(0x02, TEON, &[])]);
    assert_eq!(core.tearing(on + RISE_PS), [(on + RISE_PS, Drive::High)]);
    core.take(Time::from_ps(on + RISE_PS + 1), &[write(0x02, TEOFF, &[])]);
    let after = core.tearing(on + 5 * RISE_PS);
    assert_eq!(after, [(on + RISE_PS + 2, Drive::Low)]);
    assert_eq!(core.told(), NOTHING);
}

/// MADCTL's two mirror bits and its colour order, which it applies on the glass (7.5.29).
#[test]
fn madctl_mirrors_and_swaps_red_and_blue() {
    let mut core = sent(START);
    core.send(2, &[&[MADCTL, MX | MY]]);
    core.draw(3, [0, 0, 480, 2], &[0xf8, 0].repeat(960));
    assert_eq!(&core.image()[(478 * 480 + 5) * 3..][..3], [255, 0, 0]);
    let mut swapped = sent(START);
    swapped.send(2, &[&[MADCTL, BGR]]);
    swapped.draw(3, [206, 200, 2, 2], &[0xf8, 0].repeat(4));
    assert_eq!(swapped.seen(200, 200), [0, 0, 255]);
    swapped.send(4, &[&[INVON]]);
    assert_eq!(swapped.seen(200, 200), [255, 255, 0]);
    assert_eq!((core.told(), swapped.told()), (NOTHING, NOTHING));
}

#[test]
fn a_mode_it_does_not_show_warns() {
    for entry in [
        &[ALLPON][..],
        &[HBM, 0x02],
        &[WRCTRLD, 0x28],
        &[WRCTRLD, 0x00],
        // Bit 1 is not in the sheet. Arduino_GFX sets it to mirror the columns.
        &[MADCTL, 0x02],
    ] {
        let core = sent(&[entry]);
        assert_eq!(
            core.told(),
            (vec![], vec![Feature::PanelMode]),
            "{entry:x?}"
        );
    }
    assert_eq!(sent(&[&[HBM, 0], &[WRCTRLD, 0x20]]).told(), NOTHING);
}

/// The settings of a glass sit on the pages past the first, which two passwords open (7.1 and
/// 7.3). No library sends one, so this list is made up.
#[test]
fn a_glasss_settings_are_checked_once_its_pages_are_open() {
    const LIST: &[&[u8]] = &[
        &[PAGE, 0x20],
        &[0xf4, 0x5a],
        &[0xf5, 0x59],
        &[PAGE, 0x40],
        &[0x2a, 0x11, 0x22],
        &[PAGE, 0x00],
    ];
    let start = |list: &[&[u8]]| {
        let mut core = on_glass(LIST, list);
        core.send(2, START);
        core.draw(3, [206, 200, 2, 2], &[0xff; 8]);
        assert_eq!(core.told(), NOTHING);
        core.glass()
    };
    assert_eq!(start(LIST), (vec![], false));
    assert_eq!(start(&[]), (vec![(3, 1, 1)], true));
    // Without the first password the page stays shut.
    let mut locked = LIST.to_vec();
    locked.remove(1);
    assert_eq!(start(&locked), (vec![(3, 1, 1)], true));
}

#[test]
fn a_dark_screen_shows_no_wrong_settings_until_its_brightness_rises() {
    let list: &[&[u8]] = &[&[0xb0, 0x11]];
    let mut core = on_glass(list, START);
    core.send(2, &[&[WRDISBV, 0]]);
    core.draw(3, [206, 200, 2, 2], &[0xff; 8]);
    assert_eq!(core.glass(), (vec![], false));
    core.send(4, &[&[WRDISBV, 1]]);
    assert_eq!(core.glass(), (vec![(4, 1, 1)], true));
}

/// Its glass is a circle that lies inside the frame memory.
#[test]
fn a_glass_that_does_not_fit_or_is_not_round_is_refused() {
    let parse = |glass: &str| {
        let json = format!(
            r#"{{ "version": 1, "seed": 0,
                "analysis": {{ "transient": {{ "stop_ps": 1000000, "max_step_ps": 1000000, "grid_ps": 1000000 }} }},
                "ground": "gnd", "nets": ["gnd", "v"], "parts": [
                {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "v", "n": "gnd" }}, "voltage": {{ "value": 3.3, "unit": "V" }} }},
                {{ "name": "lcd1", "kind": "co5300",
                  "pins": {{ "VCC": "v", "GND": "gnd", "CS": "v", "SCLK": "gnd", "D0": "gnd", "D1": "gnd", "D2": "gnd", "D3": "gnd", "RST": "v", "TE": "gnd" }},
                  "output": {{ "high_drop": {{ "value": 0, "unit": "V" }}, "high_resistance": {{ "value": 25, "unit": "ohm" }}, "low_drop": {{ "value": 0, "unit": "V" }}, "low_resistance": {{ "value": 25, "unit": "ohm" }} }},
                  "input_threshold": {{ "low": {{ "value": 0.2, "unit": "1" }}, "high": {{ "value": 0.8, "unit": "1" }} }},
                  "glass": {glass} }}] }}"#
        );
        match crate::netlist::parse(json.as_bytes()) {
            Ok(_) => String::new(),
            Err(errors) => format!("{errors:?}"),
        }
    };
    assert_eq!(
        parse(r#"{ "x": 6, "y": 0, "width": 466, "height": 466 }"#),
        ""
    );
    let wide = parse(r#"{ "x": 20, "y": 0, "width": 466, "height": 466 }"#);
    assert!(wide.contains("glass.width"), "{wide}");
    let oval = parse(r#"{ "x": 6, "y": 0, "width": 466, "height": 460 }"#);
    assert!(oval.contains("Square"), "{oval}");
}
