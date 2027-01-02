//! Each part a person puts on a wire, with one wiring and one sketch on every board. The part must
//! read the same, warn the same and have its wire run the same way, as whole messages or as single
//! edges, whichever board drives it. `DIFFERENCES` lists each difference there is, with its reason.
//! One that is not listed fails, and so does a listed one that is gone.
//!
//! A new board is one line in `BOARDS` and one in `a_part_works_the_same_on`, and a new part one line
//! in `CASES`. A part that needs other calls also gets a function in the sketch, and a new chip a
//! build of it. The sketch is `packages/engine/tests/firmware/sketch/every_board/every_board.ino`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orbe_engine::coverage::Covering;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::{EdgeCursor, Input, Session, Setting, Status};
use orbe_model::Time;
use orbe_scene::Files;
use serde_json::{Value, json};

use crate::common;

const MS: u64 = 1_000_000_000;

/// A board, its cable and the socket that takes it, its chip's build of the sketch, its own pin for
/// each of `ROLES`, and the solder pads it needs joined. A board with no socket takes 5 V from `HOST`
/// on its own 5 V pin.
struct Board(
    &'static str,
    &'static str,
    &'static str,
    Program,
    &'static str,
    &'static [&'static str],
);

type Program = fn() -> Vec<(&'static str, Vec<u8>)>;

/// What the wires of `CASES` call a board's pins. `C0` to `C3` choose the sketch's function, and
/// `IO` is the supply of the chip's own pins, `5V` the pin that gives USB's 5 V and
/// `3V3` the one that gives 3.3 V, or `NONE`.
const ROLES: &str = "C0 C1 C2 C3 P1 P2 P3 SPARE AN CS MO MI CK SDA SCL IO 5V 3V3";
const ATMEGA328P: &str = "D2 D3 D4 D5 D6 D7 D9 D8 A0 D10 D11 D12 D13 A4 A5 5V 5V 3V3";
const PRO_MINI_PINS: &str = "D2 D3 D4 D5 D6 D7 D9 D8 A0 D10 D11 D12 D13 A4 A5 VCC VCC NONE";
const ESP32: &str = "GPIO13 GPIO16 GPIO17 GPIO32 GPIO4 GPIO18 GPIO19 GPIO25 GPIO34 GPIO26 GPIO23 GPIO33 GPIO27 GPIO21 GPIO22 3V3 5V 3V3";
const DEVKIT_V1_PINS: &str = "GPIO13 GPIO16 GPIO17 GPIO32 GPIO4 GPIO18 GPIO19 GPIO25 GPIO34 GPIO26 GPIO23 GPIO33 GPIO27 GPIO21 GPIO22 3V3 VIN 3V3";
const ESP32S3: &str = "GPIO15 GPIO16 GPIO17 GPIO18 GPIO4 GPIO5 GPIO7 GPIO6 GPIO1 GPIO10 GPIO11 GPIO13 GPIO12 GPIO8 GPIO9 3V3 5V 3V3";
const N16R8_PINS: &str = "GPIO15 GPIO16 GPIO17 GPIO18 GPIO4 GPIO5 GPIO7 GPIO6 GPIO1 GPIO10 GPIO11 GPIO13 GPIO12 GPIO8 GPIO9 3V3 5Vin 3V3";

const NANO: &str = "nano-board";
const UNO: &str = "uno-board";
const PRO_MINI: &str = "pro-mini-board";
const CLASSIC: &str = "esp32-devkitc-v4";
const DEVKIT_V1: &str = "esp32-devkit-v1";
const DEVKIT: &str = "esp32s3-devkitc-1";
const N16R8: &str = "esp32s3-n16r8-board";

/// The 5 V inside each USB cable.
const HOST: &str = "usb-host-5v";

#[rustfmt::skip]
const BOARDS: &[Board] = &[
    Board(NANO, "usb-cable-mini-b", "usb", atmega328p, ATMEGA328P, &[]),
    Board(UNO, "usb-cable-b", "usb", atmega328p, ATMEGA328P, &[]),
    Board(PRO_MINI, HOST, "", atmega328p, PRO_MINI_PINS, &[]),
    Board(CLASSIC, "usb-cable-micro-b", "j1", esp32, ESP32, &[]),
    Board(DEVKIT_V1, "usb-cable-micro-b", "j1", esp32, DEVKIT_V1_PINS, &[]),
    Board(DEVKIT, "usb-cable-micro-b", "j2", esp32s3, ESP32S3, &[]),
    Board(N16R8, "usb-cable-c", "com", esp32s3, N16R8_PINS, &["in_out_jumper"]),
];

/// Boards of the catalog this test leaves out, with why.
const LEFT_OUT: &[(&str, &str)] = &[
    (
        "jc3636k718",
        "its own screen, touch panel and knob hold the pins these parts need",
    ),
    (
        "xiao-esp32s3",
        "it brings out 11 pins, and none of the GPIO10 to GPIO18 the sketch uses",
    ),
];

fn atmega328p() -> Vec<(&'static str, Vec<u8>)> {
    let hex = common::repo().join("packages/engine/tests/firmware/sketch/every_board.hex");
    vec![("firmware", std::fs::read(hex).unwrap())]
}

fn esp32() -> Vec<(&'static str, Vec<u8>)> {
    let app = orbe_scratch::program(&common::fixture("every-board/esp32.bin"));
    let built = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
    let read = |file: &str| std::fs::read(built.join(file)).unwrap();
    vec![
        ("bootloader", read("bootloader.bin")),
        ("partitions", read("partitions.bin")),
        ("app", app),
    ]
}

fn esp32s3() -> Vec<(&'static str, Vec<u8>)> {
    let app = orbe_scratch::program(&common::fixture("every-board/app.bin"));
    let table = common::fixture("esp32s3-stock-blink/partitions.bin");
    vec![("app", app), ("partitions", std::fs::read(table).unwrap())]
}

/// One wiring: the sketch's function, the parts, with what sets each, and the wires. `want` is what
/// the sketch prints and the part `m` then shows. A wire takes its length after a `/`. `way` is how `line`, a pin of `m`, runs, and is
/// empty where no message could carry it. `warns` is each warning every board gives.
struct Case {
    name: &'static str,
    choice: u8,
    parts: &'static str,
    wires: &'static str,
    line: &'static str,
    way: &'static str,
    want: &'static str,
    warns: &'static str,
}

const PIXELS: &str =
    "20,0,200 20,16,199 20,32,198 20,48,197 20,64,196 20,80,195 20,96,194 20,112,193";
const SIXTEEN: &str = "20,0,200 20,16,199 20,32,198 20,48,197 20,64,196 20,80,195 20,96,194 20,112,193 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0 0,0,0";
const FOUR: &str = "20,0,200 20,16,199 20,32,198 20,48,197";

#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "neopixels", choice: 0, parts: "m=neopixel-stick-8", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND", line: "m__px1.logic.DIN", way: "messages", want: PIXELS, warns: "" },
    Case { name: "neopixels with 100 pF on their line", choice: 0, parts: "m=neopixel-stick-8 c=capacitor-ceramic-disc/capacitance/100p", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND b.P1-c.a b.GND-c.b", line: "m__px1.logic.DIN", way: "edges", want: PIXELS, warns: "" },
    Case { name: "neopixels with 1 nF on their line", choice: 0, parts: "m=neopixel-stick-8 c=capacitor-ceramic-disc/capacitance/1n", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND b.P1-c.a b.GND-c.b", line: "m__px1.logic.DIN", way: "edges", want: PIXELS, warns: "" },
    Case { name: "neopixels behind a level shifter", choice: 0, parts: "m=neopixel-stick-8 s=ahct125-dip14", wires: "b.P1-s.A1 s.Y1-m.DIN b.5V-m.5V b.GND-m.GND b.5V-s.VCC b.GND-s.GND b.GND-s.OE1 b.GND-s.OE2 b.GND-s.OE3 b.GND-s.OE4 b.GND-s.A2 b.GND-s.A3 b.GND-s.A4", line: "m__px1.logic.DIN", way: "edges", want: PIXELS, warns: "" },
    Case { name: "neopixels with an LED on the data line", choice: 0, parts: "m=neopixel-stick-8 r=resistor-axial/resistance/330 d=led-5mm", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND b.P1-r.a r.b-d.anode d.cathode-b.GND", line: "m__px1.logic.DIN", way: "edges", want: PIXELS, warns: "" },
    Case { name: "neopixels with a pull-up to 5 V", choice: 0, parts: "m=neopixel-stick-8 r=resistor-axial/resistance/10k", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND b.5V-r.a r.b-b.P1", line: "m__px1.logic.DIN", way: "edges", want: PIXELS, warns: "" },
    Case { name: "single neopixels in a row", choice: 0, parts: "m1=sk68xxmini-hs m2=sk68xxmini-hs m3=sk68xxmini-hs m4=sk68xxmini-hs", wires: "b.P1-m1.DIN b.5V-m1.VDD b.GND-m1.GND m1.DOUT-m2.DIN b.5V-m2.VDD b.GND-m2.GND m2.DOUT-m3.DIN b.5V-m3.VDD b.GND-m3.GND m3.DOUT-m4.DIN b.5V-m4.VDD b.GND-m4.GND", line: "m4.logic.DIN", way: "messages", want: FOUR, warns: "" },
    Case { name: "single neopixels with a resistor between two", choice: 0, parts: "m1=sk68xxmini-hs m2=sk68xxmini-hs m3=sk68xxmini-hs m4=sk68xxmini-hs r=resistor-axial/resistance/470", wires: "b.P1-m1.DIN b.5V-m1.VDD b.GND-m1.GND m1.DOUT-m2.DIN b.5V-m2.VDD b.GND-m2.GND b.5V-m3.VDD b.GND-m3.GND m3.DOUT-m4.DIN b.5V-m4.VDD b.GND-m4.GND m2.DOUT-r.a r.b-m3.DIN", line: "m3.logic.DIN", way: "messages", want: FOUR, warns: "" },
    Case { name: "single neopixels with a level shifter between two", choice: 0, parts: "m1=sk68xxmini-hs m2=sk68xxmini-hs m3=sk68xxmini-hs m4=sk68xxmini-hs s=ahct125-dip14", wires: "b.P1-m1.DIN b.5V-m1.VDD b.GND-m1.GND m1.DOUT-m2.DIN b.5V-m2.VDD b.GND-m2.GND b.5V-m3.VDD b.GND-m3.GND m3.DOUT-m4.DIN b.5V-m4.VDD b.GND-m4.GND m2.DOUT-s.A1 s.Y1-m3.DIN b.5V-s.VCC b.GND-s.GND b.GND-s.OE1 b.GND-s.OE2 b.GND-s.OE3 b.GND-s.OE4 b.GND-s.A2 b.GND-s.A3 b.GND-s.A4", line: "m3.logic.DIN", way: "edges", want: FOUR, warns: "" },
    Case { name: "single neopixels on two supplies", choice: 0, parts: "m1=sk68xxmini-hs m2=sk68xxmini-hs m3=sk68xxmini-hs m4=sk68xxmini-hs hub=usb-host-5v", wires: "b.P1-m1.DIN b.5V-m1.VDD b.GND-m1.GND m1.DOUT-m2.DIN b.5V-m2.VDD b.GND-m2.GND m2.DOUT-m3.DIN hub.VBUS-m3.VDD b.GND-m3.GND m3.DOUT-m4.DIN hub.VBUS-m4.VDD b.GND-m4.GND hub.GND-b.GND", line: "m3.logic.DIN", way: "messages", want: FOUR, warns: "" },
    Case { name: "single neopixels, one without its ground", choice: 0, parts: "m1=sk68xxmini-hs m2=sk68xxmini-hs m3=sk68xxmini-hs m4=sk68xxmini-hs", wires: "b.P1-m1.DIN b.5V-m1.VDD b.GND-m1.GND m1.DOUT-m2.DIN b.5V-m2.VDD b.GND-m2.GND m2.DOUT-m3.DIN b.5V-m3.VDD m3.DOUT-m4.DIN b.5V-m4.VDD b.GND-m4.GND", line: "m3.logic.DIN", way: "messages", want: "20,0,200 20,16,199 0,0,0 0,0,0", warns: "rating.voltage@m3.pin.DIN" },
    Case { name: "more neopixels than the sketch sends", choice: 0, parts: "m=neopixel-ring-16", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND", line: "m__px8.logic.DIN", way: "messages", want: SIXTEEN, warns: "" },
    Case { name: "i2c motion sensor", choice: 1, parts: "m=gy-521", wires: "b.SDA-m.SDA b.SCL-m.SCL b.5V-m.VCC b.GND-m.GND", line: "m__u.logic.SCL", way: "messages", want: "3C silent, 68 answers 68, 76 silent", warns: "" },
    Case { name: "i2c motion sensor without power", choice: 1, parts: "m=gy-521", wires: "b.SDA-m.SDA b.SCL-m.SCL b.GND-m.GND", line: "", way: "", want: "3C silent, 68 silent, 76 silent", warns: "rating.supply_low@m__u.pin.VDD rating.supply_low@m__u.pin.VLOGIC" },
    Case { name: "i2c pressure sensor", choice: 1, parts: "m=gy-bmp280", wires: "b.SDA-m.SDA b.SCL-m.SCL b.3V3-m.VCC b.GND-m.GND", line: "m__u__sensor.logic.SCK", way: "messages", want: "3C silent, 68 silent, 76 answers 58", warns: "" },
    Case { name: "i2c display", choice: 1, parts: "m=oled-ssd1306-128x64", wires: "b.SDA-m.SDA b.SCL-m.SCL b.5V-m.VCC b.GND-m.GND", line: "m__display.logic.SCL", way: "messages", want: "3C answers, 68 silent, 76 silent, 2 bytes lit", warns: "" },
    Case { name: "spi max7219", choice: 2, parts: "m=max7219-matrix-8x8", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.5V-m.VCC b.GND-m.GND", line: "m__matrix.logic.CLK", way: "messages", want: "34 bytes lit", warns: "" },
    Case { name: "spi max7219 behind a level shifter", choice: 2, parts: "m=max7219-matrix-8x8 s=ahct125-dip14", wires: "b.CK-s.A1 s.Y1-m.CLK b.MO-s.A2 s.Y2-m.DIN b.CS-s.A3 s.Y3-m.CS b.5V-m.VCC b.GND-m.GND b.5V-s.VCC b.GND-s.GND b.GND-s.OE1 b.GND-s.OE2 b.GND-s.OE3 b.GND-s.OE4 b.GND-s.A4", line: "m__matrix.logic.CLK", way: "edges", want: "34 bytes lit", warns: "" },
    Case { name: "spi max7219 chain at 8 MHz", choice: 11, parts: "m1=max7219-matrix-8x8 m2=max7219-matrix-8x8", wires: "b.CK-m1.CLK b.MO-m1.DIN b.CS-m1.CS b.5V-m1.VCC b.GND-m1.GND m1.CLK-m2.CLK m1.DOUT-m2.DIN m1.CS-m2.CS b.5V-m2.VCC b.GND-m2.GND", line: "m2__matrix.logic.CLK", way: "messages", want: "34 bytes lit", warns: "" },
    Case { name: "spi max7219 chain at 8 MHz on a long wire", choice: 11, parts: "m1=max7219-matrix-8x8 m2=max7219-matrix-8x8", wires: "b.CK-m1.CLK b.MO-m1.DIN b.CS-m1.CS b.5V-m1.VCC b.GND-m1.GND m1.CLK-m2.CLK m1.DOUT-m2.DIN/2m m1.CS-m2.CS b.5V-m2.VCC b.GND-m2.GND", line: "", way: "", want: "34 bytes lit", warns: "net.slow_edge@net.m1__DOUT" },
    Case { name: "spi 74hc595", choice: 2, parts: "m=hc595-dip16", wires: "b.CK-m.SRCLK b.MO-m.SER b.CS-m.RCLK b.IO-m.VCC b.IO-m.SRCLR b.GND-m.GND b.GND-m.OE", line: "m.logic.SRCLK", way: "messages", want: "QA to QH 10100101", warns: "" },
    Case { name: "spi display", choice: 9, parts: "m=lcd-st7789-240x240", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND", line: "m__display.logic.SCLK", way: "messages", want: "2 bytes lit", warns: "" },
    Case { name: "spi display with 22 pF on its clock", choice: 9, parts: "m=lcd-st7789-240x240 c=capacitor-ceramic-disc/capacitance/22p", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.CK-c.a b.GND-c.b", line: "m__display.logic.SCLK", way: "messages", want: "2 bytes lit", warns: "" },
    Case { name: "spi display with 22 pF on its data line", choice: 9, parts: "m=lcd-st7789-240x240 c=capacitor-ceramic-disc/capacitance/22p", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.MO-c.a b.GND-c.b", line: "m__display.logic.SCLK", way: "messages", want: "2 bytes lit", warns: "" },
    Case { name: "spi display with 10 nF on its clock", choice: 9, parts: "m=lcd-st7789-240x240 c=capacitor-ceramic-disc/capacitance/10n", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.CK-c.a b.GND-c.b", line: "m__display.logic.SCLK", way: "edges", want: "0 bytes lit", warns: "chip.input_level@m__display.pin.SCLK" },
    Case { name: "spi display with a slow CS", choice: 9, parts: "m=lcd-st7789-240x240 r=resistor-axial/resistance/4.7k c=capacitor-ceramic-disc/capacitance/10n", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-r.a r.b-m.CS b.P1-m.DC r.b-c.a b.GND-c.b b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND", line: "m__display.logic.SCLK", way: "messages", want: "0 bytes lit", warns: "chip.input_level@m__display.pin.CS" },
    Case { name: "spi display with a slow DC", choice: 9, parts: "m=lcd-st7789-240x240 r=resistor-axial/resistance/4.7k c=capacitor-ceramic-disc/capacitance/10n", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-r.a r.b-m.DC r.b-c.a b.GND-c.b b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND", line: "m__display.logic.SCLK", way: "messages", want: "0 bytes lit", warns: "chip.input_level@m__display.pin.DC chip.protocol@m__display chip.unmodeled_feature@m__display" },
    Case { name: "spi display with an LED on its data line", choice: 9, parts: "m=lcd-st7789-240x240 r=resistor-axial/resistance/1k d=led-5mm", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.MO-r.a r.b-d.anode d.cathode-b.GND", line: "m__display.logic.SCLK", way: "messages", want: "2 bytes lit", warns: "" },
    Case { name: "spi display with a 74hc595 on its clock and data", choice: 9, parts: "m=lcd-st7789-240x240 s=hc595-dip16", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.CK-s.SRCLK b.MO-s.SER b.IO-s.VCC b.IO-s.SRCLR b.GND-s.RCLK b.GND-s.OE b.GND-s.GND", line: "m__display.logic.SCLK", way: "edges", want: "2 bytes lit", warns: "" },
    Case { name: "spi display behind a level shifter", choice: 9, parts: "m=lcd-st7789-240x240 s=ahct125-dip14", wires: "b.CS-m.CS b.P1-m.DC b.IO-m.RST b.GND-m.BL b.IO-m.VCC b.GND-m.GND b.CK-s.A1 s.Y1-m.CLK b.MO-s.A2 s.Y2-m.DIN b.5V-s.VCC b.GND-s.GND b.GND-s.OE1 b.GND-s.OE2 b.GND-s.OE3 b.GND-s.OE4 b.GND-s.A3 b.GND-s.A4", line: "m__display.logic.SCLK", way: "edges", want: "2 bytes lit", warns: "" },
    Case { name: "shiftOut max7219", choice: 3, parts: "m=max7219-matrix-8x8", wires: "b.CK-m.CLK b.MO-m.DIN b.CS-m.CS b.5V-m.VCC b.GND-m.GND", line: "m__matrix.logic.CLK", way: "messages", want: "34 bytes lit", warns: "" },
    Case { name: "shiftOut 74hc595", choice: 3, parts: "m=hc595-dip16", wires: "b.CK-m.SRCLK b.MO-m.SER b.CS-m.RCLK b.IO-m.VCC b.IO-m.SRCLR b.GND-m.GND b.GND-m.OE", line: "m.logic.SRCLK", way: "messages", want: "QA to QH 10100101", warns: "" },
    Case { name: "one-wire ds18b20", choice: 4, parts: "m=ds18b20 r=resistor-axial/resistance/4.7k", wires: "b.P1-m.DQ b.IO-m.VDD b.GND-m.GND b.IO-r.a b.P1-r.b", line: "m.logic.DQ", way: "edges", want: "present, 25 C", warns: "" },
    Case { name: "pulse of an hc-sr04", choice: 5, parts: "m=hc-sr04", wires: "b.P1-m.TRIG b.P2-m.ECHO b.5V-m.VCC b.GND-m.GND", line: "m.logic.TRIG", way: "edges", want: "100 cm", warns: "" },
    Case { name: "analog potentiometer", choice: 6, parts: "m=potentiometer-wh148/resistance/10k", wires: "b.IO-m.a b.AN-m.wiper b.GND-m.b", line: "", way: "", want: "50%", warns: "" },
    Case { name: "rotary encoder", choice: 7, parts: "m=ky-040", wires: "b.P1-m.CLK b.P2-m.DT b.IO-m.VCC b.GND-m.GND", line: "", way: "", want: "turn, 4", warns: "" },
    Case { name: "spi 74hc595 after its pins rested on pull-ups", choice: 12, parts: "m=hc595-dip16", wires: "b.CK-m.SRCLK b.MO-m.SER b.CS-m.RCLK b.IO-m.VCC b.IO-m.SRCLR b.GND-m.GND b.GND-m.OE", line: "m.logic.SRCLK", way: "messages", want: "QA to QH 10100101", warns: "" },
    Case { name: "sd card", choice: 13, parts: "m=microsd-module-5v", wires: "b.CK-m.SCK b.MO-m.MOSI b.MI-m.MISO b.CS-m.CS b.5V-m.VCC b.GND-m.GND", line: "m__card.logic.SCLK", way: "messages", want: "card", warns: "" },
    Case { name: "sd card without its miso wire", choice: 13, parts: "m=microsd-module-5v", wires: "b.CK-m.SCK b.MO-m.MOSI b.CS-m.CS b.5V-m.VCC b.GND-m.GND", line: "", way: "", want: "no card", warns: "chip.link_miswired@m__card" },
    Case { name: "servo", choice: 8, parts: "m=servo-sg90", wires: "b.P3-m.SIGNAL b.5V-m.VCC b.GND-m.GND", line: "m.logic.SIGNAL", way: "edges", want: "123 degrees", warns: "" },
    Case { name: "open input beside the one read", choice: 10, parts: "r=resistor-axial/resistance/10k s=tactile-switch-6mm", wires: "b.IO-r.a b.P1-r.b b.IO-s.a b.SPARE-s.b", line: "", way: "", want: "high", warns: "" },
];

/// Why a board differs. `Real` is what the board does on a bench too. `Fault` is orbe's own, and
/// the change that mends it takes its line out.
enum Why {
    Real(&'static str),
    Fault(&'static str),
}
use Why::{Fault, Real};

/// The cases, the boards, what each of those boards shows in each of those cases, and why.
type Difference = (
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
    Why,
);

const FALSE_NOTE: &str = "notes messages it does not send";

#[rustfmt::skip]
const DIFFERENCES: &[Difference] = &[
    (&["neopixels", "neopixels with a pull-up to 5 V"], &[DEVKIT, N16R8], &["warns chip.input_level@m__px1.pin.DIN"], Real("its 3.3 V high is under the 3.5 V a pixel on 5 V guarantees to read")),
    (&["neopixels with an LED on the data line"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["warns chip.input_level@m__px1.pin.DIN"], Real("the LED pulls its 3.3 V high further under the 3.5 V a pixel on 5 V guarantees to read")),
    (&["neopixels with a pull-up to 5 V"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["warns rating.voltage@b__mod__u1.pin.GPIO4"], Real("the resistor lifts a 3.3 V pin over its supply")),
    (&["single neopixels in a row", "single neopixels with a resistor between two", "single neopixels with a level shifter between two", "single neopixels on two supplies", "single neopixels, one without its ground"], &[DEVKIT, N16R8], &["warns chip.input_level@m1.pin.DIN"], Real("its 3.3 V high is under the 3.5 V a pixel on 5 V guarantees to read")),
    (&["spi max7219", "shiftOut max7219"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["warns chip.input_level@m__matrix.pin.CLK", "warns chip.input_level@m__matrix.pin.DIN", "warns chip.input_level@m__matrix.pin.LOAD"], Real("its 3.3 V high is under the 3.5 V the MAX7219 guarantees to read")),
    (&["spi max7219 chain at 8 MHz", "spi max7219 chain at 8 MHz on a long wire"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["warns chip.input_level@m1__matrix.pin.CLK", "warns chip.input_level@m2__matrix.pin.CLK", "warns chip.input_level@m1__matrix.pin.DIN", "warns chip.input_level@m1__matrix.pin.LOAD", "warns chip.input_level@m2__matrix.pin.LOAD"], Real("its 3.3 V high is under the 3.5 V the MAX7219 guarantees to read")),
    (&["pulse of an hc-sr04"], &[DEVKIT, N16R8], &["warns rating.voltage@b__mod__u1.pin.GPIO5"], Real("the sensor answers with 5 V, over what a 3.3 V pin takes")),
    (&["pulse of an hc-sr04"], &[CLASSIC, DEVKIT_V1], &["warns rating.voltage@b__mod__u1.pin.GPIO18"], Real("the sensor answers with 5 V, over what a 3.3 V pin takes")),
    (&["i2c pressure sensor"], &[NANO, UNO], &["warns rating.voltage@m__u__sensor.pin.SCK", "warns rating.voltage@m__u__sensor.pin.SDI"], Real("the ATmega328P's pull-ups lift the bus over the 3.3 V sensor's supply")),
    (&["i2c pressure sensor"], &[UNO], &["runs as edges"], Real("nothing on the Uno loads its 3.3 V rail, so a bus over a pin's limit stays on its edges there")),
    (&["i2c pressure sensor"], &[PRO_MINI], &["has no 3.3 V pin"], Real("the board makes 5 V alone")),
    (&["i2c pressure sensor"], &[UNO], &["warns rating.voltage@m__u__sensor.pin.VDD"], Real("nothing on the Uno loads its 3.3 V rail, which the bus then lifts, and the Nano's USB chip does")),
    (&["i2c motion sensor without power"], &[NANO, UNO, PRO_MINI], &["warns rating.voltage@m__u.pin.SCL"], Real("the ATmega328P's 5 V lifts the bus just past the unpowered sensor's limit, and 3.3 V does not")),
    (&["i2c motion sensor without power"], &[NANO, UNO, PRO_MINI], &["warns rating.voltage@m__u.pin.SDA"], Real("after a wire timeout the chip holds SCL low while SDA is free, which takes the unpowered sensor's limit under SDA")),
    (&["spi 74hc595 after its pins rested on pull-ups"], &[NANO], &["warns chip.input_level@m.pin.SRCLK"], Real("the LED on D13 holds the pin's pull-up between the levels the register guarantees to read")),
    (&["spi display", "spi display with 22 pF on its clock", "spi display with 22 pF on its data line", "spi display with 10 nF on its clock", "spi display with a slow CS", "spi display with a slow DC", "spi display with an LED on its data line", "spi display with a 74hc595 on its clock and data", "spi display behind a level shifter"], &[NANO, UNO, PRO_MINI], &["warns rating.voltage@m__display.pin.VCC"], Real("the supply of a 5 V board's pins is over the panel's 4.6 V")),

    (&["neopixels"], &[NANO, UNO, PRO_MINI], &["runs as edges", FALSE_NOTE], Fault("an ATmega328P sends the first pixel no message, and the note says it does")),
    (&["neopixels with 100 pF on their line", "neopixels with 1 nF on their line", "neopixels behind a level shifter", "neopixels with an LED on the data line", "neopixels with a pull-up to 5 V", "single neopixels with a level shifter between two"], &[NANO, UNO, PRO_MINI, CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &[FALSE_NOTE], Fault("the note does not look at what ran")),
    (&["servo"], &[NANO, UNO, PRO_MINI, CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &[FALSE_NOTE], Fault("the note does not look at what ran")),
    (&["spi 74hc595", "spi 74hc595 after its pins rested on pull-ups"], &[NANO, UNO, PRO_MINI], &["runs as edges"], Fault("an ATmega328P's SPI hardware sends a 74HC595 no message, and its shiftOut does")),
    (&["spi 74hc595", "spi 74hc595 after its pins rested on pull-ups"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["runs as edges"], Fault("an ESP32's SPI hardware sends a 74HC595 no message")),
    (&["spi max7219 behind a level shifter"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &[FALSE_NOTE], Fault("the note does not look at what ran")),
    (&["spi display with a slow CS"], &[NANO, UNO, PRO_MINI], &["runs as edges"], Fault("an ATmega328P sends no message past a capacitor this large on CS")),
    (&["spi display with 10 nF on its clock"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["stops at chip.link_unsupported"], Fault("an ESP32 sends the display messages alone, which this capacitor is too large for, so the run stops and names it")),
    (&["spi display behind a level shifter"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["warns rating.voltage@m__display.pin.DIN", "warns rating.voltage@m__display.pin.SCLK"], Real("the shifter gives 5 V to a panel that runs on 3.3 V")),
    (&["shiftOut max7219"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["runs as edges", FALSE_NOTE], Fault("only an ATmega328P's shiftOut is read as messages, and the note says this one is")),
    (&["shiftOut 74hc595"], &[CLASSIC, DEVKIT_V1, DEVKIT, N16R8], &["runs as edges"], Fault("only an ATmega328P's shiftOut is read as messages")),
    (&["open input beside the one read"], &[CLASSIC, DEVKIT_V1], &["warns chip.floating_input@b__mod__u1.pin.GPIO25"], Fault("reading one pin of a port counts as reading them all")),
    (&["open input beside the one read"], &[DEVKIT, N16R8], &["warns chip.floating_input@b__mod__u1.pin.GPIO6"], Fault("reading one pin of a port counts as reading them all")),
];

/// One test for each board, so they run side by side.
macro_rules! a_part_works_the_same_on {
    ($($test:ident: $board:expr,)*) => {
        mod a_part_works_the_same_on {
            use super::*;
            $(#[test]
            fn $test() {
                works_the_same_on($board);
            })*
        }

        const TESTED: &[&str] = &[$($board),*];
    };
}

a_part_works_the_same_on! {
    nano: NANO,
    uno: UNO,
    pro_mini: PRO_MINI,
    esp32: CLASSIC,
    esp32_devkit_v1: DEVKIT_V1,
    esp32s3: DEVKIT,
    esp32s3_n16r8: N16R8,
}

fn works_the_same_on(name: &str) {
    let catalog = catalog();
    let board = BOARDS.iter().find(|board| board.0 == name).unwrap();
    let mut found = BTreeSet::new();
    for case in CASES {
        let shows = differences(case, board, &catalog);
        found.extend(shows.into_iter().map(|shows| (case.name, shows)));
    }
    let mut wrong = Vec::new();
    let mut listed = BTreeSet::new();
    for (cases, boards, shows, why) in DIFFERENCES {
        if !boards.contains(&name) {
            continue;
        }
        let (Real(why) | Fault(why)) = why;
        for case in *cases {
            for shows in *shows {
                let entry = (*case, shows.to_string());
                if !found.contains(&entry) {
                    wrong.push(format!(
                        "gone, so take it out: {case} on {name} {shows}, {why}"
                    ));
                }
                listed.insert(entry);
            }
        }
    }
    for (case, shows) in found.difference(&listed) {
        wrong.push(format!("not in DIFFERENCES: {case} on {name} {shows}"));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

fn catalog() -> Vec<(String, Vec<u8>)> {
    (orbe_scene::folders_in(&common::repo().join("parts")).into_iter())
        .flat_map(|(id, folder)| {
            (folder.into_iter()).map(move |(path, bytes)| (format!("{id}/{path}"), bytes))
        })
        .collect()
}

/// An ESP32 sends a display messages alone. Where a capacitor is too large for the clock, the run
/// says so and names both.
#[test]
fn an_esp32_names_the_clock_a_capacitor_is_too_large_for() {
    let name = "spi display with 10 nF on its clock";
    let case = CASES.iter().find(|case| case.name == name).unwrap();
    for board in BOARDS.iter().filter(|b| [CLASSIC, DEVKIT].contains(&b.0)) {
        let (_, mut session, _) = open(case, board, &catalog());
        session.advance_to(Time::from_ps(400 * MS));
        let said = session.fault().unwrap().message_with(&|r| r.to_string());
        assert!(
            said.contains("with its clock at 4 MHz, and the capacitor at #c.pin.a is too large"),
            "{said}"
        );
    }
}

/// FastLED's highs for a 0 are half as long as Adafruit NeoPixel's on an ESP32. The sketch sends
/// ten pixels on GPIO18, last all one color.
#[test]
fn fastled_lights_its_pixels_bare_and_with_a_capacitor_on_their_line() {
    fn fastled() -> Vec<(&'static str, Vec<u8>)> {
        let built = common::repo().join("packages/socs/espressif/tests/fixtures/esp32");
        let mut files = esp32();
        files.retain(|(name, _)| *name != "app");
        files.push((
            "app",
            orbe_scratch::program(&built.join("fastled/fastled.ino.bin")),
        ));
        files
    }
    let board = Board(CLASSIC, "usb-cable-micro-b", "j1", fastled, ESP32, &[]);
    let want = ["2,1,3"; 10].into_iter().chain(["0,0,0"; 6]);
    let want = want.collect::<Vec<_>>().join(" ").leak();
    #[rustfmt::skip]
    let lines = [
        ("bare", "m=neopixel-ring-16", ""),
        ("100 pF", "m=neopixel-ring-16 c=capacitor-ceramic-disc/capacitance/100p", " b.P2-c.a b.GND-c.b"),
        ("1 nF", "m=neopixel-ring-16 c=capacitor-ceramic-disc/capacitance/1n", " b.P2-c.a b.GND-c.b"),
    ];
    for (name, parts, more) in lines {
        let wires = format!("b.P2-m.DIN b.5V-m.5V b.GND-m.GND{more}").leak();
        #[rustfmt::skip]
        let case = Case { name, choice: 0, parts, wires, line: "", way: "", want, warns: "" };
        let none: [String; 0] = [];
        assert_eq!(differences(&case, &board, &catalog()), none, "{name}");
    }
}

/// A high the pin itself starts is one the pixels see. A frame whose first bit begins as the
/// floating pin turns on keeps every colour. A pin held high for 5 ms before the frame, driven or by
/// its pull-up, is no bit, and the sketch hears of it.
#[test]
fn a_high_the_pin_starts_counts_whatever_the_pin_did_before() {
    fn program() -> Vec<(&'static str, Vec<u8>)> {
        let hex = "packages/engine/tests/firmware/pixel_first_high.hex";
        vec![("firmware", std::fs::read(common::repo().join(hex)).unwrap())]
    }
    let board = Board(UNO, "usb-cable-b", "usb", program, ATMEGA328P, &[]);
    let lines = [
        ("first bit as the pin turns on", 0, vec![]),
        ("5 ms high first", 1, vec!["chip.protocol"]),
        ("5 ms on its pull-up first", 2, vec!["chip.protocol"]),
    ];
    for (name, choice, warns) in lines {
        #[rustfmt::skip]
        let case = Case { name, choice, parts: "m=neopixel-stick-8", wires: "b.P1-m.DIN b.5V-m.5V b.GND-m.GND", line: "", way: "", want: "", warns: "" };
        let (netlist, mut session, _) = open(&case, &board, &catalog());
        session.advance_to(Time::from_ps(100 * MS));
        // Green comes first.
        let lit = ["158,0,200"; 8].join(" ");
        assert_eq!(shown(&netlist, &session), Some(lit), "{name}");
        let codes: Vec<_> = (session.diagnostics().iter()).map(|w| w.code()).collect();
        assert_eq!(codes, warns, "{name}");
    }
}

/// The usual 470 ohm in front of a stick, and a capacitor from a cable's 100 pF up. While the line
/// keeps up, every colour is right and nothing warns. Once it is too slow the colours are wrong,
/// and a warning says why, up to a line so slow that the pixels see no high at all.
#[test]
fn a_line_too_slow_for_its_pixels_always_says_so() {
    let catalog = catalog();
    let sweep = |board: &Board, farads: &str, right: bool| {
        let parts = format!(
            "m=neopixel-stick-8 r=resistor-axial/resistance/470 c=capacitor-ceramic-disc/capacitance/{farads}"
        );
        #[rustfmt::skip]
        let case = Case { name: "slow line", choice: 0, parts: parts.leak(), wires: "b.P1-r.a r.b-m.DIN b.5V-m.5V b.GND-m.GND r.b-c.a b.GND-c.b", line: "", way: "", want: PIXELS, warns: "" };
        let found = differences(&case, board, &catalog);
        let says = |what: &str| found.iter().any(|found| found.starts_with(what));
        let named = says("warns chip.protocol@m") || says("warns chip.input_level@m__px1.pin.DIN");
        let got = (found.is_empty(), says("reads "), named);
        let want = (right, !right, !right);
        assert_eq!(got, want, "{} {farads}: {found:?}", board.0);
    };
    std::thread::scope(|scope| {
        for board in (BOARDS.iter()).filter(|board| [UNO, CLASSIC, DEVKIT].contains(&board.0)) {
            scope.spawn(|| {
                sweep(board, "330p", true);
                for farads in ["1n", "6.8n", "22n", "100n"] {
                    sweep(board, farads, false);
                }
            });
        }
    });
}

/// A board that joins the catalog joins this test, or says why not.
#[test]
fn every_board_of_the_catalog_is_here() {
    let mut boards = BTreeSet::new();
    for (id, folder) in orbe_scene::folders_in(&common::repo().join("parts")) {
        let card = String::from_utf8(folder["part.jsonc"].clone()).unwrap();
        let card: Value = jsonc_parser::parse_to_serde_value(&card, &Default::default()).unwrap();
        let tagged = |tag: &str| {
            card["tags"]
                .as_array()
                .is_some_and(|tags| tags.contains(&tag.into()))
        };
        if tagged("board") && tagged("microcontroller") {
            boards.insert(id);
        }
    }
    let run = BOARDS.iter().map(|board| board.0);
    assert_eq!(run.clone().collect::<Vec<_>>(), TESTED);
    let known = run.chain(LEFT_OUT.iter().map(|out| out.0));
    assert_eq!(boards, known.map(str::to_string).collect());
}

/// The sketch reads `P1`. A slide switch that moves it between ground and the supply leaves it open
/// for a moment and is quiet. A button with no resistor, a switch with one end leg open and a
/// resistor whose other wire was forgotten leave it loose, and each warns.
#[test]
fn an_input_warns_when_it_stays_loose_and_not_while_a_switch_moves() {
    let catalog = catalog();
    let slide = "s=slide-switch-ss12d00";
    #[rustfmt::skip]
    let cases = [
        ("moving switch", slide, "b.GND-s.1 b.P1-s.2 b.IO-s.3", false),
        ("end leg left open", slide, "b.GND-s.1 b.P1-s.2", true),
        ("button without its resistor", "s=tactile-switch-6mm", "b.IO-s.a b.P1-s.b", true),
        ("forgotten wire", "s=resistor-axial/resistance/10k", "b.P1-s.a", true),
    ];
    for (name, parts, wires, warns) in cases {
        for board in BOARDS {
            let case = Case {
                name,
                choice: 10,
                parts,
                wires,
                line: "",
                way: "",
                want: "",
                warns: "",
            };
            let (_, mut session, _) = open(&case, board, &catalog);
            session.advance_to(Time::from_ps(500 * MS));
            let (bytes, _) = session.serial_since(Default::default()).unwrap();
            assert!(!bytes.is_empty(), "{name} on {} never read", board.0);
            if parts == slide {
                for leg in [3.0, 1.0, 3.0] {
                    let (field, value) = ("position".into(), Finite::new(leg).unwrap());
                    let setting = Setting::Level { field, value };
                    let (part, at) = (Name::new("s").unwrap(), session.now());
                    session.apply(&Input { part, at, setting }).unwrap();
                    session.advance_to(Time::from_ps(at.as_ps() + 100 * MS));
                }
            }
            let found: Vec<_> = (session.diagnostics().iter())
                .filter(|warning| warning.code() == "chip.floating_input")
                .map(|warning| (warning.at(), warning.refs()))
                .collect();
            assert_eq!(
                found.len(),
                usize::from(warns),
                "{name} on {}: {found:?}",
                board.0
            );
        }
    }
}

/// How `case` on `board` differs from what it says of every board.
fn differences(case: &Case, board: &Board, catalog: &[(String, Vec<u8>)]) -> Vec<String> {
    if board.4.ends_with(" NONE") && case.wires.contains("b.3V3") {
        return vec!["has no 3.3 V pin".into()];
    }
    let (netlist, mut session, accepted) = open(case, board, catalog);
    let mut printed = String::new();
    let mut turned = false;
    for ms in (5..=500).step_by(5) {
        let status = session.advance_to(Time::from_ps(ms * MS));
        let (bytes, _) = session.serial_since(Default::default()).unwrap();
        printed = bytes.iter().map(|sent| char::from(sent.byte)).collect();
        // An ESP32's ROM prints how it starts, and ends with the bootloader's entry.
        if let Some((_, rest)) = printed.split_once("\r\nentry 0x") {
            printed = rest.split_once("\r\n").map_or("", |(_, own)| own).into();
        }
        if status != Status::Running || printed.ends_with("done\r\n") {
            break;
        }
        if printed == "turn\r\n" && !turned {
            let (field, value) = ("detents".into(), Finite::new(2.0).unwrap());
            let setting = Setting::Level { field, value };
            let (part, at) = (Name::new("m__encoder").unwrap(), session.now());
            session.apply(&Input { part, at, setting }).unwrap();
            turned = true;
        }
    }
    // Long enough that an input left loose warns.
    session.advance_to(Time::from_ps(session.now().as_ps() + 60 * MS));
    if let Some(fault) = session.fault() {
        return vec![format!("stops at {}", fault.code())];
    }

    let mut found = Vec::new();
    let mut reads: Vec<String> = printed.lines().map(str::to_string).collect();
    if reads.pop_if(|line| line == "done").is_none() {
        reads.push("and never ends".into());
    }
    reads.extend(shown(&netlist, &session));
    if reads.join(", ") != case.want {
        found.push(format!("reads {}", reads.join(", ")));
    }

    if !case.way.is_empty() {
        let (changes, _) = session.edges_since(EdgeCursor::default()).unwrap();
        let line =
            |signal: usize| session.signals()[signal].to_string() == format!("#{}", case.line);
        let edges = changes.iter().any(|change| line(change.signal));
        let sent =
            session.sent_spi_records() || session.sent_bang_records() || session.sent_i2c_records();
        let way = if sent || !edges { "messages" } else { "edges" };
        if way != case.way {
            found.push(format!("runs as {way}"));
        }
        let noted = session.coverage().iter().any(|covered| match covered.kind {
            Covering::PulseRecords => true,
            Covering::SpiRecords => session.spi_records_now(),
            Covering::BangRecords => session.bang_records_now(),
            _ => false,
        });
        if noted && way == "edges" {
            found.push(FALSE_NOTE.into());
        }
    }

    let warned: BTreeSet<String> = (session.diagnostics().iter())
        .map(|warning| (warning.code(), warning.refs()[0].to_string()))
        .filter(|warning| !accepted.contains(&(warning.0.to_string(), warning.1.clone())))
        .map(|(code, part)| format!("{code}@{}", part.trim_start_matches('#')))
        .collect();
    let wanted: BTreeSet<String> = case.warns.split_whitespace().map(str::to_string).collect();
    found.extend(
        warned
            .difference(&wanted)
            .map(|warning| format!("warns {warning}")),
    );
    found.extend(
        wanted
            .difference(&warned)
            .map(|warning| format!("misses {warning}")),
    );
    found
}

/// What the part `m` shows: each pixel's red, green and blue, how many bytes of a display's
/// memory are lit, a servo's
/// angle or a shift register's outputs.
fn shown(netlist: &Value, session: &Session) -> Option<String> {
    let parts = netlist["parts"].as_array().unwrap();
    let mine = || {
        parts
            .iter()
            .filter(|part| part["name"].as_str().unwrap().starts_with('m'))
    };
    let name = |part: &Value| Name::new(part["name"].as_str().unwrap()).unwrap();
    let pixels: Vec<String> = mine()
        .filter_map(|part| Some(session.leds(&name(part))?.chain().pixels))
        .flatten()
        .map(|[green, red, blue]| format!("{green},{red},{blue}"))
        .collect();
    if !pixels.is_empty() {
        return Some(pixels.join(" "));
    }
    mine().find_map(|part| {
        if let Some(display) = session.display(&name(part)) {
            let lit = display.image().iter().filter(|byte| **byte > 0).count();
            return Some(format!("{lit} bytes lit"));
        }
        if part["kind"] == "sg90" {
            return Some(format!("{:.0} degrees", session.angle(&name(part))?));
        }
        let probe = session.probe().unwrap();
        (part["kind"] == "hc595").then(|| {
            let high = |pin: &str| {
                let net = Name::new(part["pins"][pin].as_str().unwrap()).unwrap();
                probe.get(&Ref::Net(net)).unwrap().get() > 1.0
            };
            let bits = ["QA", "QB", "QC", "QD", "QE", "QF", "QG", "QH"].map(high);
            let bits: String = bits.map(|bit| if bit { '1' } else { '0' }).iter().collect();
            format!("QA to QH {bits}")
        })
    })
}

type Accepted = BTreeSet<(String, String)>;

/// `case` on `board`, and each warning a part's own card accepts.
fn open(case: &Case, board: &Board, catalog: &[(String, Vec<u8>)]) -> (Value, Session, Accepted) {
    let Board(id, cable, socket, program, pins, joined) = board;
    let block = common::repo().join("blocks/nano-button-led/block.jsonc");
    let mut files = vec![(PathBuf::from("block.jsonc"), std::fs::read(block).unwrap())];
    let mut parts = json!({ "b": { "type": id }, "usb": { "type": cable } });
    for (param, bytes) in program() {
        parts["b"][param] = param.into();
        files.push((param.into(), bytes));
    }
    for pads in *joined {
        parts["b"][pads] = "closed".into();
    }
    for part in case.parts.split(' ') {
        let (name, set) = part.split_once('=').unwrap();
        let set: Vec<&str> = set.split('/').collect();
        parts[name] = json!({ "type": set[0] });
        if let [_, param, value] = set[..] {
            parts[name][param] = value.into();
        }
    }
    let pin = |name: &str| {
        let role = ROLES
            .split(' ')
            .zip(pins.split(' '))
            .find(|(role, _)| name.strip_prefix("b.") == Some(role));
        role.map_or(name.to_string(), |(_, own)| format!("b.{own}"))
    };
    let choice = (0..4)
        .filter(|bit| case.choice >> bit & 1 == 1)
        .map(|bit| (format!("b.C{bit}"), "b.GND"));
    let wires: Vec<Value> = (case.wires.split(' '))
        .map(|wire| {
            let (wire, length) = wire.split_once('/').unwrap_or((wire, ""));
            let (a, b) = wire.split_once('-').unwrap();
            match length {
                "" => json!([pin(a), pin(b)]),
                length => json!([pin(a), pin(b), { "length": length }]),
            }
        })
        .chain(choice.map(|(a, b)| json!([pin(&a), pin(b)])))
        .chain((socket.is_empty()).then(|| json!(["usb.VBUS", pin("b.5V")])))
        .chain((socket.is_empty()).then(|| json!(["usb.GND", "b.GND"])))
        .collect();
    let place = match *socket {
        "" => json!({ "at": [100, 0, 0] }),
        socket => json!({ "mate": format!("b.{socket}") }),
    };
    let scene = json!({
        "format": 4, "parts": parts, "wires": wires, "ground": "b.GND", "world": { "temperature": 25 },
        "layout": { "b": { "at": [0, 0, 0] }, "usb": place },
    });
    files.push(("scene.jsonc".into(), scene.to_string().into_bytes()));
    let files = Files::memory(files).with_catalog(catalog.to_vec());
    let read = orbe_scene::read(&files, Path::new("scene.jsonc"))
        .unwrap_or_else(|found| panic!("{} on {id}: {found:#?}", case.name));
    let session = Session::open_json(read.json.as_bytes(), &read.blobs).unwrap();
    let accepted = (read.refs.accepts.iter())
        .flat_map(|accept| {
            accept
                .refs
                .iter()
                .map(|part| (accept.warning.clone(), part.clone()))
        })
        .collect();
    (serde_json::from_str(&read.json).unwrap(), session, accepted)
}
