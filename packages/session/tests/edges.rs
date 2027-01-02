//! The edge check and the run's notes on what it simplifies, on Blocks as a maker runs them: a
//! long wire on an I2C line marks it `near` with the fix, a reading a simplification affects
//! carries its note, and `open` gives one line for what the run did not check.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            walk(&path, &format!("{prefix}{name}/"), out);
        } else {
            out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
        }
    }
}

/// Block `block` opened as it ships, its scene's text passed through `edit`.
fn open(block: &str, edit: impl Fn(String) -> String) -> (Live, String) {
    open_with(block, edit, &[])
}

/// [`open`] with each of `replaced`, a file's name in the Block and its bytes, in place of it.
fn open_with(
    block: &str,
    edit: impl Fn(String) -> String,
    replaced: &[(&str, &[u8])],
) -> (Live, String) {
    let mut files = Vec::new();
    walk(&repo().join("blocks").join(block), "", &mut files);
    for (name, bytes) in &mut files {
        if name == "scene.jsonc" {
            let text = edit(String::from_utf8(bytes.clone()).unwrap());
            *bytes = text.into_bytes();
        }
        if let Some((_, with)) = replaced.iter().find(|(file, _)| file == name) {
            *bytes = with.to_vec();
        }
    }
    let mut catalog = Vec::new();
    walk(&repo().join("parts"), "", &mut catalog);
    let files = Files::memory(files).with_catalog(catalog);
    let mut live = Live::new("t", files);
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());
    (live, reply.text())
}

fn run(live: &mut Live, line: &str) -> orbe_session::Reply {
    live.run(&Command::parse(line, Path::new("")).unwrap().unwrap())
}

/// The I2C backpack's `SDA` and `SCL` jumpers given `length` each.
fn long_i2c(length: &str) -> impl Fn(String) -> String {
    let length = length.to_string();
    move |text: String| {
        text.replace(
            r#"["bb.a8", "lcd.SDA"]"#,
            &format!(r#"["bb.a8", "lcd.SDA", {{ "length": "{length}" }}]"#),
        )
        .replace(
            r#"["bb.a9", "lcd.SCL"]"#,
            &format!(r#"["bb.a9", "lcd.SCL", {{ "length": "{length}" }}]"#),
        )
    }
}

/// The edge readings near their limit after the LCD's first 1.2 s.
fn edges_near(length: &str) -> Vec<orbe_session::NearRead> {
    let (mut live, _) = open("nano-lcd1602-i2c", long_i2c(length));
    assert!(run(&mut live, "step 1200ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(seen.warnings.is_empty(), "{:?}", seen.warnings);
    (seen.near.into_iter())
        .filter(|read| read.text().contains("slowest edge"))
        .collect()
}

/// The backpack's 100 kHz bus is Standard-mode, so each line's rise from 0.3 to 0.7 of a step is
/// held to the I2C specification's 1000 ns. At 1 m it rises in 434 ns and in 798 ns with twice
/// its wiring, so it is clean. At 1.5 m it rises in 610 ns, and in 1150 ns with twice its
/// wiring, so it is near.
#[test]
fn an_i2c_line_that_passes_only_with_short_wires_is_near_with_the_fix() {
    assert!(edges_near("1m").is_empty());
    let near = edges_near("150cm");
    assert_eq!(near.len(), 2, "{near:?}");
    for read in &near {
        assert!(
            read.text().contains(
                "of the 1000 ns rise the I2C specification allows in Standard-mode, up to 100 kHz (NXP UM10204, Table 11), so twice its wiring would take it past"
            ),
            "{}",
            read.text()
        );
        assert!(
            read.fix()
                .contains("inside the 1000 ns rise the I2C specification allows"),
            "{}",
            read.fix()
        );
        assert!(read.fix().contains("Keep them short"), "{}", read.fix());
        assert!(!read.inside());
    }
}

/// At 3 m each line rises in 1138 ns, past Standard-mode's 1000 ns.
#[test]
fn an_i2c_line_too_slow_for_its_clock_warns_once() {
    let (mut live, _) = open("nano-lcd1602-i2c", long_i2c("3m"));
    assert!(run(&mut live, "step 1200ms").ok());
    let seen = live.seen(&[]).unwrap();
    let slow: Vec<_> = (seen.warnings.iter())
        .filter(|d| d.code == "net.slow_edge")
        .collect();
    assert_eq!(slow.len(), 2, "{:?}", seen.warnings);
    for warning in &slow {
        let text = warning.text().as_str().to_string();
        assert!(
            text.contains("past the 1000 ns rise the I2C specification allows in Standard-mode"),
            "{text}"
        );
        let fix = warning.json["margin"]["fix"].as_str().unwrap_or_default();
        assert!(
            fix.contains("at most the 1000 ns rise the I2C specification allows"),
            "{fix}"
        );
    }
    // The screen still shows its text, since the run lands each edge at once.
    let text = run(&mut live, "get @lcd.text").text();
    assert!(text.contains("Hello"), "{text}");
}

#[test]
fn a_wait_for_a_level_on_a_bus_that_runs_as_records_is_refused() {
    let (mut live, _) = open("nano-lcd-st7789", |text| text);
    // The sketch has started its SPI hardware by then.
    assert!(run(&mut live, "step 100ms").ok());
    let reply = run(&mut live, "step --until @nano.D13 high --timeout 10ms");
    assert!(!reply.ok());
    assert!(
        reply
            .text()
            .contains("carries an SPI bus that runs as records"),
        "{}",
        reply.text()
    );
}

/// A wait that starts before the sketch starts its SPI hardware ends with `no_reading` where the
/// bus goes to records, rather than running to its timeout on a line the records hold still.
#[test]
fn a_wait_on_a_bus_whose_spi_hardware_starts_during_it_is_refused_there() {
    for (lead, wait) in [
        ("", "step --until @nano.D13 high --timeout 200ms"),
        ("step 10ms", "step --until @matrix.CLK high --timeout 2s"),
    ] {
        let (mut live, _) = open("nano-max7219-scroll", |text| text);
        if !lead.is_empty() {
            assert!(run(&mut live, lead).ok());
        }
        let reply = run(&mut live, wait);
        let text = reply.text();
        assert!(!reply.ok(), "{wait}: {text}");
        assert!(text.contains("error[no_reading]"), "{wait}: {text}");
        // The sketch calls `SPI.begin()` at about 66.6 ms, so the wait stops there.
        assert!(text.contains("runs as records by t=66."), "{wait}: {text}");
    }
}

/// A sketch that bit-bangs a bus of shift registers, as LedControl does, runs it as records
/// once its clock and data pins are both outputs. A wait for a level there that starts before
/// then ends with `no_reading` where they become outputs, and a reading of them carries the
/// records' note.
#[test]
fn a_wait_on_a_bus_a_sketch_bit_bangs_is_refused_once_its_pins_are_outputs() {
    let (mut live, _) = open("nano-max7219-matrix", |text| text);
    assert!(run(&mut live, "step 60ms").ok());
    let reply = run(&mut live, "step --until @matrix.CLK high --timeout 200ms");
    let text = reply.text();
    assert!(!reply.ok(), "{text}");
    assert!(text.contains("error[no_reading]"), "{text}");
    assert!(text.contains("runs as records by t=66."), "{text}");
    for pin in ["@nano.D13", "@matrix.CLK"] {
        let got = run(&mut live, &format!("get {pin}")).text();
        assert!(got.contains("note:"), "{pin}: {got}");
    }
}

/// `nano-shift-leds` with its 74HC595's `SRCLK` on `D13` and the sketch sending each byte with
/// the SPI hardware, as `SPI.transfer` does.
fn shift_leds_on_spi() -> Live {
    let firmware = include_bytes!("../../engine/tests/firmware/hc595_spi.hex");
    let (live, _) = open_with(
        "nano-shift-leds",
        |text| text.replace(r#"["bb.i1", "bb.i23"]"#, r#"["bb.a1", "bb.j23"]"#),
        &[("build/shift.ino.hex", firmware)],
    );
    live
}

/// A 74HC595 on the SPI hardware's `SCK` and `MOSI` runs on its edges, though a sketch that
/// toggled those pins by hand would run as records. A wait for its clock's level, from the start
/// or once the module runs, reaches the level, and a reading of its lines carries no records
/// note.
#[test]
fn a_wait_on_a_74hc595_the_spi_hardware_drives_reaches_its_level() {
    for lead in ["", "step 70ms"] {
        let mut live = shift_leds_on_spi();
        if !lead.is_empty() {
            assert!(run(&mut live, lead).ok());
        }
        let reply = run(&mut live, "step --until @u1.SRCLK high --timeout 200ms");
        let text = reply.text();
        assert!(reply.ok(), "{lead}: {text}");
        assert!(text.contains("@u1.SRCLK high at"), "{lead}: {text}");
        for pin in ["@u1.SRCLK", "@u1.SER", "@nano.D13", "@nano.led_l"] {
            let got = run(&mut live, &format!("get {pin}")).text();
            assert!(!got.contains("note:"), "{lead} {pin}: {got}");
        }
    }
}

/// The SPI records' note goes on the clock and data lines a display takes as records, and not on
/// its chip select, whose edges the run solves.
#[test]
fn the_records_note_is_on_clock_and_data_and_not_on_chip_select() {
    for block in ["nano-lcd-st7789", "devkitc-lcd-st7789"] {
        let (mut live, opened) = open(block, |text| text);
        assert!(
            opened.contains("once the sketch sends data over a bus"),
            "{opened}"
        );
        assert!(run(&mut live, "step 300ms").ok());
        let note = "takes SPI as whole records";
        for pin in ["@lcd.CLK", "@lcd.DIN"] {
            let got = run(&mut live, &format!("get {pin}")).text();
            assert!(got.contains(note), "{block} {pin}: {got}");
        }
        let cs = run(&mut live, "get @lcd.CS").text();
        assert!(!cs.contains(note), "{block}: {cs}");
    }
}

/// A snapshot gives once each note of what it shows, and a failed `expect` the note of its
/// reading. A passing `expect` carries none.
#[test]
fn a_snapshot_and_a_failed_expect_carry_the_notes_of_their_readings() {
    let (mut live, _) = open("nano-lcd-st7789", |text| text);
    assert!(run(&mut live, "step 300ms").ok());
    let snapshot = run(&mut live, "snapshot").text();
    assert_eq!(
        snapshot
            .matches("note: lcd.display takes SPI as whole records")
            .count(),
        1,
        "{snapshot}"
    );
    let passed = run(&mut live, "expect @nano.D13 low");
    assert!(passed.ok(), "{}", passed.text());
    assert!(!passed.text().contains("note:"), "{}", passed.text());
    let failed = run(&mut live, "expect @nano.D13 high");
    assert!(!failed.ok());
    assert!(
        failed
            .text()
            .contains("note: lcd.display takes SPI as whole records"),
        "{}",
        failed.text()
    );
    assert!(
        failed.json()["data"]["notes"]
            .as_array()
            .is_some_and(|n| n.len() == 2),
        "{}",
        failed.json()
    );
}

/// An I2C bus runs as records only once its I2C hardware drives the pins, so `open` counts it as
/// a thing not checked once a bus runs as records, and a run whose firmware never starts the
/// I2C hardware simplified nothing. One that does counts it.
#[test]
fn an_i2c_bus_counts_once_its_hardware_runs() {
    let blink = std::fs::read(repo().join("blocks/nano-button-led/build/button.ino.hex")).unwrap();
    let (mut live, opened) =
        open_with("nano-oled", |text| text, &[("build/hello.ino.hex", &blink)]);
    assert!(
        opened.contains(
            "1 thing not checked in this scene once the sketch sends data over a bus; `orbe sheet --only bench` lists it"
        ),
        "{opened}"
    );
    assert!(run(&mut live, "step 300ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(seen.not_checked.is_empty(), "{:?}", seen.not_checked);
    let (mut live, _) = open("nano-oled", |text| text);
    assert!(run(&mut live, "step 300ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert_eq!(seen.not_checked.len(), 1, "{:?}", seen.not_checked);
}

/// A line no bus clock paces, which the edge check does not judge, is on the list once, and a
/// reading of it carries no note, since the run solves it as ever.
#[test]
fn a_line_the_edge_check_leaves_unjudged_is_listed() {
    // Two sensors on one 1-Wire line, which counts once.
    let (mut live, opened) = open("nano-ds18b20", |text| text);
    assert!(opened.contains("1 thing not checked"), "{opened}");
    assert!(run(&mut live, "step 100ms").ok());
    let snapshot = run(&mut live, "snapshot").text();
    assert!(!snapshot.contains("note:"), "{snapshot}");
}

/// nano-oled with no breadboard: the Nano at the origin, the OLED 30 cm along X, and a jumper
/// from each Nano pin to the OLED's, `length` given on the bus jumpers when it is `Some`.
fn oled_apart(length: Option<&'static str>) -> impl Fn(String) -> String {
    move |_| {
        let hint = length.map_or(String::new(), |l| format!(r#", {{ "length": "{l}" }}"#));
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/hello.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "oled": {{ "type": "oled-ssd1306-128x64" }},
  }},
  "layout": {{
    "nano": {{ "at": [0, 0, 0] }},
    "usb": {{ "mate": "nano.usb" }},
    "oled": {{ "at": [300, 0, 0] }},
  }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["nano.GND", "oled.GND"],
    ["nano.5V", "oled.VCC"],
    ["nano.A5", "oled.SCL"{hint}],
    ["nano.A4", "oled.SDA"{hint}],
  ],
}}"#
        )
    }
}

/// The OLED's 400 kHz lines' near readings, by net, after its first frame.
fn oled_near(length: Option<&'static str>) -> Vec<(String, f64)> {
    let (mut live, _) = open("nano-oled", oled_apart(length));
    assert!(run(&mut live, "step 300ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(seen.warnings.is_empty(), "{:?}", seen.warnings);
    (seen.near.into_iter())
        .filter(|read| read.text().contains("slowest edge"))
        .map(|read| {
            assert!(
                read.text().contains("Fast-mode, up to 400 kHz"),
                "{}",
                read.text()
            );
            let seconds = read.json["reading"].as_f64().unwrap();
            (read.json["refs"][0].as_str().unwrap().to_string(), seconds)
        })
        .collect()
}

/// A jumper to a module the layout places counts the distance between its ends there, so an
/// OLED 30 cm from the Nano judges as one with 45 cm jumpers, 30 cm times the slack, and not
/// as the 10 cm a jumper with no place counts.
#[test]
fn a_jumper_to_a_placed_module_counts_its_layout_length() {
    let placed = oled_near(None);
    let given = oled_near(Some("45cm"));
    assert_eq!(placed.len(), 2, "{placed:?}");
    assert_eq!(given.len(), 2, "{given:?}");
    for ((net, at), (other, want)) in placed.iter().zip(&given) {
        assert_eq!(net, other);
        assert!(
            (at - want).abs() / want < 0.03,
            "{net}: {at} against {want}"
        );
    }
}

/// An HD44780's `D0` is a parallel data pin, not a QSPI panel's clocked `D0`, so the list leaves
/// it out when the maker wires it.
#[test]
fn a_parallel_lcd_s_d0_is_not_listed_as_a_clocked_line() {
    let wired = |text: String| {
        text.replacen(
            r#""wires": ["#,
            r#""wires": [
    ["bb.c38", "bb.g7"],"#,
            1,
        )
    };
    let (_, opened) = open("nano-lcd1602", wired);
    assert!(!opened.contains("not checked"), "{opened}");
}

/// A `chip.input_level` warning for a slow line names a smaller resistor or capacitor (and a
/// slower clock for a clocked line) in its `fix:` line, not a buffer or level shifter.
#[test]
fn a_slow_input_level_warning_names_a_slow_line_fix() {
    let slow_clock = |text: String| {
        text.replacen(
            r#""lcd": { "type": "lcd-st7789-240x240" },"#,
            r#""lcd": { "type": "lcd-st7789-240x240" }, "c1": { "type": "capacitor-ceramic-disc", "capacitance": "10n" },"#,
            1,
        )
        .replacen(
            r#""wires": ["#,
            r#""wires": [["lcd.CLK", "c1.a"], ["nano.GND", "c1.b"],"#,
            1,
        )
    };
    let (mut live, _) = open("nano-lcd-st7789", slow_clock);
    let reply = run(&mut live, "step 600ms").text();
    assert!(
        reply.contains("warning[chip.input_level] lcd.CLK rose only to"),
        "{reply}"
    );
    assert!(
        reply.contains(
            "fix: Use a smaller resistor or capacitor on the line, or run the clock slower"
        ),
        "{reply}"
    );
    assert!(!reply.contains("level shifter"), "{reply}");

    let slow_cs = |text: String| {
        text.replacen(
            r#""lcd": { "type": "lcd-st7789-240x240" },"#,
            r#""lcd": { "type": "lcd-st7789-240x240" }, "r1": { "type": "resistor-axial", "resistance": "4.7k" }, "c1": { "type": "capacitor-ceramic-disc", "capacitance": "10n" },"#,
            1,
        )
        .replacen(
            r##"["bb.h3", "bb.h27", { "color": "#f1c40f" }], // D10 to CS"##,
            r#"["bb.h3", "r1.a"], ["r1.b", "bb.h27"], ["r1.b", "c1.a"], ["nano.GND", "c1.b"],"#,
            1,
        )
    };
    let (mut live, _) = open("nano-lcd-st7789", slow_cs);
    let reply = run(&mut live, "step 600ms").text();
    assert!(
        reply.contains("warning[chip.input_level] lcd.CS fell only to"),
        "{reply}"
    );
    assert!(
        reply.contains(
            "fix: Use a smaller resistor or capacitor on the line, or run the clock slower"
        ),
        "{reply}"
    );
    assert!(!reply.contains("level shifter"), "{reply}");

    let slow_pixels = |text: String| {
        text.replacen(
            r#""stick": { "type": "neopixel-stick-8" },"#,
            r#""stick": { "type": "neopixel-stick-8" }, "c1": { "type": "capacitor-ceramic-disc", "capacitance": "10n" },"#,
            1,
        )
        .replacen(
            r#""wires": ["#,
            r#""wires": [["stick.DIN", "c1.a"], ["nano.GND", "c1.b"],"#,
            1,
        )
    };
    let (mut live, _) = open("nano-neopixel-stick", slow_pixels);
    let reply = run(&mut live, "step 100ms").text();
    assert!(
        reply.contains("warning[chip.input_level] stick.DIN rose only to"),
        "{reply}"
    );
    assert!(
        reply.contains("fix: Use a smaller resistor or capacitor on the line so each pulse rises"),
        "{reply}"
    );
    assert!(!reply.contains("level shifter"), "{reply}");
}

/// A line that runs as edges, such as a servo, a NeoPixel stick driven by an ATmega328P or a
/// display whose sketch never starts SPI, is never noted as running as whole records.
#[test]
fn a_line_that_runs_as_edges_is_not_noted_as_whole_records() {
    let (mut live, opened) = open("nano-servo-sweep", |text| text);
    assert!(!opened.contains("not checked"), "{opened}");
    assert!(run(&mut live, "step 100ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(seen.not_checked.is_empty(), "{:?}", seen.not_checked);
    let signal = run(&mut live, "get @servo.SIGNAL").text();
    assert!(!signal.contains("note:"), "{signal}");

    let (mut live, _) = open("nano-neopixel-stick", |text| text);
    assert!(run(&mut live, "step 100ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(
        seen.not_checked
            .iter()
            .all(|note| !note.contains("as whole records")),
        "{:?}",
        seen.not_checked
    );
    let din = run(&mut live, "get @stick.DIN").text();
    assert!(!din.contains("note:"), "{din}");

    let blink =
        std::fs::read(repo().join("blocks/devkitc-button-led/build/button.ino.bin")).unwrap();
    let (mut live, _) = open_with(
        "devkitc-lcd-st7789",
        |text| text,
        &[("build/hello.ino.bin", &blink)],
    );
    assert!(run(&mut live, "step 100ms").ok());
    let seen = live.seen(&[]).unwrap();
    assert!(
        seen.not_checked
            .iter()
            .all(|note| !note.contains("as whole records")),
        "{:?}",
        seen.not_checked
    );
    let clk = run(&mut live, "get @lcd.CLK").text();
    assert!(!clk.contains("note:"), "{clk}");
}

/// A 3.3 V ESP32-S3 on a slow line into a part on 5 V never reaches the part's 3.5 V high, so the
/// fix names the level shifter, for a pulse train and for a slow rise that a clock paces. Its low
/// reaches ground all the same, so a slow fall keeps the slow line's fix.
#[test]
fn a_slow_line_from_a_pin_whose_supply_is_too_low_names_the_level_shifter() {
    let too_low = |reply: &str, warning: &str| {
        assert!(reply.contains(warning), "{reply}");
        assert!(
            reply.contains("fix: Drive the pin at a level the part's sheet guarantees")
                && reply.contains("level shifter on the part's own supply"),
            "{reply}"
        );
        assert!(!reply.contains("fix: Use a smaller resistor"), "{reply}");
    };

    let pixels = |_| {
        r#"{
          "format": 4,
          "parts": {
            "board": { "type": "esp32s3-devkitc-1", "app": "build/hello.ino.bin", "partitions": "build/hello.ino.partitions.bin" },
            "usb": { "type": "usb-cable-micro-b" },
            "stick": { "type": "neopixel-stick-8" },
            "r1": { "type": "resistor-axial", "resistance": "470" },
            "c1": { "type": "capacitor-ceramic-disc", "capacitance": "1n" },
          },
          "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
          "ground": "board.GND",
          "wires": [
            ["board.5V", "stick.5V"], ["board.GND", "stick.GND"],
            ["board.GPIO4", "r1.a"], ["r1.b", "stick.DIN"],
            ["stick.DIN", "c1.a"], ["c1.b", "board.GND"],
          ],
        }"#
        .to_string()
    };
    let sketch = repo().join("packages/scene/tests/fixtures/every-board/app.bin");
    let sketch = orbe_scratch::program(&sketch);
    let (mut live, _) = open_with(
        "devkitc-lcd-st7789",
        pixels,
        &[("build/hello.ino.bin", &sketch)],
    );
    let reply = run(&mut live, "step 600ms").text();
    too_low(&reply, "warning[chip.input_level] stick.DIN rose only to");

    // The diode empties the capacitor at once, so only the rise is slow.
    let slow_dc = |text: String| {
        text.replacen(
            r#""lcd": { "type": "lcd-st7789-240x240" },"#,
            r#""lcd": { "type": "lcd-st7789-240x240" }, "r1": { "type": "resistor-axial", "resistance": "4.7k" }, "c1": { "type": "capacitor-ceramic-disc", "capacitance": "10n" }, "d1": { "type": "diode-1n4007" },"#,
            1,
        )
        .replacen(r#"["bb.i22", "bb.i23","#, r#"["board.5V", "lcd.VCC","#, 1)
        .replacen(
            r##"["bb.j19", "bb.g28", { "color": "#8e44ad" }], // GPIO4 to DC"##,
            r#"["bb.j19", "r1.a"], ["r1.b", "bb.g28"], ["r1.b", "c1.a"], ["board.GND", "c1.b"], ["r1.b", "d1.anode"], ["r1.a", "d1.cathode"],"#,
            1,
        )
    };
    let (mut live, _) = open("devkitc-lcd-st7789", slow_dc);
    let reply = run(&mut live, "step 600ms").text();
    too_low(&reply, "warning[chip.input_level] lcd.DC rose only to");

    let slow_cs = |text: String| {
        text.replacen(
            r#""lcd": { "type": "lcd-st7789-240x240" },"#,
            r#""lcd": { "type": "lcd-st7789-240x240" }, "r1": { "type": "resistor-axial", "resistance": "4.7k" }, "c1": { "type": "capacitor-ceramic-disc", "capacitance": "10n" },"#,
            1,
        )
        .replacen(r#"["bb.i22", "bb.i23","#, r#"["board.5V", "lcd.VCC","#, 1)
        .replacen(
            r##"["bb.j7", "bb.h27", { "color": "#f1c40f" }], // GPIO10 to CS"##,
            r#"["bb.j7", "r1.a"], ["r1.b", "bb.h27"], ["r1.b", "c1.a"], ["board.GND", "c1.b"],"#,
            1,
        )
    };
    let (mut live, _) = open("devkitc-lcd-st7789", slow_cs);
    let reply = run(&mut live, "step 600ms").text();
    let (_, fell) = (reply.split_once("warning[chip.input_level] lcd.CS fell only to"))
        .unwrap_or_else(|| panic!("{reply}"));
    let fix = fell.lines().nth(1).unwrap();
    assert!(
        fix.contains("fix: Use a smaller resistor or capacitor on the line, or run the clock"),
        "{reply}"
    );
}
