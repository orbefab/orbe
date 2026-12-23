//! Stock Arduino-ESP32 sketches, built with the plain ESP32S3 Dev Module fqbn, on the
//! DevKitC-1. Each fixture's app and partition table are the images named in
//! `packages/engine/tests/firmware/esp32s3/arduino/stock/NOTICE`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_session::{Command, Data, Files, Group, Live, Met, Snapshot};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

#[path = "../../scene/tests/common/mod.rs"]
mod layout;

/// The fixture plus every catalog part, with each part's own parts nested inside its folder.
fn project(name: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = repo();
    copy_dir(
        &root.join("packages/scene/tests/fixtures").join(name),
        dir.path(),
    );
    let catalog = root.join("parts");
    let mut ids: Vec<String> = fs::read_dir(&catalog)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| catalog.join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();
    for id in &ids {
        let dest = dir.path().join("parts").join(id);
        copy_dir(&catalog.join(id), &dest);
        layout::nest_uses(&catalog, &dest, &mut Vec::new());
    }
    dir
}

fn run(live: &mut Live, project: &Path, line: &str) -> Data {
    let command = Command::parse(line, project).unwrap().unwrap();
    let reply = live.run(&command);
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.data
}

fn open(name: &str) -> (tempfile::TempDir, Live) {
    let project = project(name);
    let mut live = Live::new("t", Files::disk());
    let Data::Opened { diagnostics, .. } = run(&mut live, project.path(), "open") else {
        panic!("open opened nothing");
    };
    // The board's card accepts its own LED's supply minimum, which shows marked.
    assert!(
        diagnostics.iter().all(|d| d.accepted().is_some()),
        "{diagnostics:?}"
    );
    (project, live)
}

fn play(name: &str, lines: &[&str]) {
    let (project, mut live) = open(name);
    for line in lines {
        run(&mut live, project.path(), line);
    }
}

/// The picosecond `pin` is at `level`: now, when it already is, or at its next edge.
fn edge_on(live: &mut Live, project: &Path, pin: &str, level: &str) -> u64 {
    let line = format!("step --until @board.{pin} {level} --timeout 30ms");
    let Data::Stepped(stepped) = run(live, project, &line) else {
        panic!("{line} did not step");
    };
    match stepped.met {
        Some(Met::Edge(ps) | Met::At(ps)) => ps,
        met => panic!("{line}: {met:?}"),
    }
}

/// `pin`'s next whole PWM cycle, from a rising edge: its period and its high time, in ps.
fn cycle_on(live: &mut Live, project: &Path, pin: &str) -> (u64, u64) {
    edge_on(live, project, pin, "low");
    let rise = edge_on(live, project, pin, "high");
    let fall = edge_on(live, project, pin, "low");
    let next = edge_on(live, project, pin, "high");
    (next - rise, fall - rise)
}

/// GPIO18's next whole PWM cycle, from a rising edge: its period and its high time, in ps.
fn cycle(live: &mut Live, project: &Path) -> (u64, u64) {
    cycle_on(live, project, "GPIO18")
}

/// `duty` of `2^bits` steps of `period` ps, to the nearest ps. The chip rounds the high time
/// to its 480 MHz tick, 2083 ps.
fn high(period: u64, duty: u64, bits: u32) -> u64 {
    (duty * period + (1 << (bits - 1))) >> bits
}

fn near(got: u64, want: u64, within: u64) -> bool {
    got.abs_diff(want) <= within
}

#[test]
fn a_stock_blink_lights_the_led_and_prints_ready() {
    play(
        "esp32s3-stock-blink",
        &[
            "step 300ms",
            "expect @led1 lit",
            r#"expect serial contains "ready""#,
            "step 500ms",
            "expect @led1 off",
            "expect no diagnostics",
        ],
    );
}

#[test]
fn a_stock_sketch_prints_ready_and_ticks() {
    play(
        "esp32s3-stock-serial",
        &[
            "step 300ms",
            r#"expect serial contains "ready""#,
            r#"expect serial contains "tick""#,
            "expect no diagnostics",
        ],
    );
}

#[test]
fn a_stock_sketch_reads_the_divider_in_millivolts() {
    play(
        "esp32s3-stock-adc",
        &[
            "step 400ms",
            r#"expect serial contains "raw 1779 mv 1650""#,
            "expect no diagnostics",
        ],
    );
}

#[test]
fn a_stock_sketch_reads_a_button() {
    play(
        "esp32s3-stock-button",
        &[
            "step 300ms",
            r#"expect serial contains "open""#,
            "press @btn1",
            "step 100ms",
            r#"expect serial contains "down""#,
            "expect no diagnostics",
        ],
    );
}

#[test]
fn a_stock_sketch_latches_the_board_rgb_led() {
    play(
        "esp32s3-stock-rgb",
        &[
            "step 300ms",
            "expect @board.led rgb(0,40,0)",
            r#"expect serial contains "ready""#,
            "expect no diagnostics",
        ],
    );
}

/// A 10 ohm pull-down on GPIO38 holds the RMT's high at 3.3 V * 10 / (16.5 + 10), 1.25 V,
/// under the board LED's typical switch point, half of 3.3 V. The LED would not read the
/// colour, so it warns
/// once, the LED latches nothing, and the sketch runs on.
#[test]
fn a_stock_rgb_led_write_through_a_10_ohm_pull_down_warns_and_latches_nothing() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "rpd": { "type": "resistor-axial", "resistance": "10ohm" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.GPIO38", "rpd.a"],
        ["rpd.b", "board.GND"]
      ],
      "ground": "board.GND"
    }"#;
    let (project, mut live, warning) = expect_link_levels(
        "esp32s3-stock-rgb",
        scene,
        &["step 300ms", r#"expect serial contains "ready""#],
    );
    assert!(warning.contains("board.GPIO38"), "{warning}");
    assert!(warning.contains("RMT"), "{warning}");
    // The LED's DIN sits inside the board, so the warning names the board pin on its net,
    // once, since that pin and its net share the name.
    assert!(warning.contains("but board.GPIO38 sees"), "{warning}");
    assert!(!warning.contains("on board.GPIO38"), "{warning}");
    assert!(
        warning.contains("sees its high at 1.25 V, at or under the 1.65 V it reads as high"),
        "{warning}"
    );
    assert!(warning.contains("so it ignores the data"), "{warning}");
    let reply = live.run(
        &Command::parse("get @board.led.color", project.path())
            .unwrap()
            .unwrap(),
    );
    assert_eq!(reply.text(), "board.led.color rgb(0,0,0) not latched yet");
}

/// Each pixel of the stick and the colour it shows, `0xRRGGBB`, after each frame the sketch
/// sends: eight colours, then eight others 20 ms later.
const FIRST: [&str; 8] = [
    "rgb(255,0,0)",
    "rgb(0,255,0)",
    "rgb(0,0,255)",
    "rgb(255,255,0)",
    "rgb(0,255,255)",
    "rgb(255,0,255)",
    "rgb(16,32,48)",
    "rgb(128,64,32)",
];
const SECOND: [&str; 8] = [
    "rgb(1,2,3)",
    "rgb(64,0,0)",
    "rgb(0,64,0)",
    "rgb(0,0,64)",
    "rgb(128,128,128)",
    "rgb(10,20,30)",
    "rgb(192,255,238)",
    "rgb(255,255,255)",
];

/// The stick on `power`, `board.5V` or `board.3V3`, with `din` the wires from GPIO4 to DIN
/// and any parts they need in `parts`.
fn stick_scene(power: &str, parts: &str, din: &str) -> String {
    format!(
        r#"{{
      "format": 4,
      "parts": {{
        "board": {{ "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" }},
        "usb": {{ "type": "usb-cable-micro-b" }},
        {parts}
        "stick": {{ "type": "neopixel-stick-8" }}
      }},
      "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "board.j2" }} }},
      "wires": [
        {din},
        ["{power}", "stick.5V"],
        ["board.GND", "stick.GND"]
      ],
      "ground": "board.GND"
    }}"#
    )
}

/// The stick from 3.3 V, below its 3.7 V minimum, warns `rating.supply_low` on each pixel's
/// VDD and nothing else.
fn only_supply_low(live: &mut Live, project: &Path) {
    let text = live
        .run(&Command::parse("snapshot", project).unwrap().unwrap())
        .text();
    let found: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("warning[") || line.starts_with("error["))
        .collect();
    assert!(!found.is_empty(), "{text}");
    for line in found {
        assert!(
            line.starts_with("warning[rating.supply_low] stick."),
            "{text}"
        );
    }
}

/// A 3.3 V DIN into a stick on 5 V sits between the pixels' guaranteed 1.5 V low and 3.5 V
/// high. A typical pixel reads it high above 2.5 V, so every pixel shows its colour, and DIN
/// warns `chip.input_level` once, a margin warning that names the fix.
fn stick_frames_from_5v(fixture: &str) {
    let scene = stick_scene("board.5V", "", r#"["board.GPIO4", "stick.DIN"]"#);
    let (project, mut live) = open_scene(fixture, &scene);
    let path = project.path();
    for (marker, colors) in [("first", FIRST), ("second", SECOND)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "{marker}""#),
        );
        run(&mut live, path, "step 1ms");
        for (k, color) in colors.iter().enumerate() {
            run(
                &mut live,
                path,
                &format!("expect @stick.px{} {color}", k + 1),
            );
        }
    }
    let snap_text = live
        .run(&Command::parse("snapshot", path).unwrap().unwrap())
        .text();
    let warnings: Vec<&str> = snap_text
        .lines()
        .filter(|line| line.starts_with("warning["))
        .collect();
    let [warning] = warnings[..] else {
        panic!("expected one warning:\n{snap_text}");
    };
    assert!(
        warning.starts_with("warning[chip.input_level] stick.DIN held 3.3 V"),
        "{snap_text}"
    );
    assert!(warning.contains("reads it as high"), "{snap_text}");
    assert!(snap_text.contains("fix: "), "{snap_text}");
}

/// Every pixel of the stick has latched nothing.
fn all_dark(live: &mut Live, project: &Path, why: &str) {
    for k in 1..=8 {
        let reply = live.run(
            &Command::parse(&format!("get @stick.px{k}.color"), project)
                .unwrap()
                .unwrap(),
        );
        assert_eq!(
            reply.text(),
            format!("stick.px{k}.color rgb(0,0,0) not latched yet"),
            "{why} px{k}"
        );
    }
}

/// The sketch sends each frame as one RMT transmission. With the stick on `scene`, every pixel
/// shows its own colour, after the first frame and again after the second.
fn stick_frames(fixture: &str, scene: &str) {
    let (project, mut live) = open_scene(fixture, scene);
    let path = project.path();
    for (marker, colors) in [("first", FIRST), ("second", SECOND)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "{marker}""#),
        );
        run(&mut live, path, "step 1ms");
        for (k, color) in colors.iter().enumerate() {
            run(
                &mut live,
                path,
                &format!("expect @stick.px{} {color}", k + 1),
            );
        }
    }
    only_supply_low(&mut live, path);
}

fn stick_from_3v3() -> String {
    stick_scene("board.3V3", "", r#"["board.GPIO4", "stick.DIN"]"#)
}

#[test]
fn a_stock_neopixel_sketch_lights_every_pixel_of_a_3v3_stick() {
    stick_frames("esp32s3-stock-neopixel", &stick_from_3v3());
}

#[test]
fn a_stock_rmt_write_lights_every_pixel_of_a_3v3_stick() {
    stick_frames("esp32s3-stock-rmtstrip", &stick_from_3v3());
}

#[test]
fn a_stock_neopixel_sketch_into_a_5v_stick_runs_typical_and_warns_input_level() {
    stick_frames_from_5v("esp32s3-stock-neopixel");
}

#[test]
fn a_stock_rmt_write_into_a_5v_stick_runs_typical_and_warns_input_level() {
    stick_frames_from_5v("esp32s3-stock-rmtstrip");
}

/// A 330 ohm resistor in series with DIN, as the pixel's sheet recommends, changes no level a
/// pixel reads, so every pixel shows what it shows wired straight.
#[test]
fn a_stock_neopixel_through_a_series_resistor_lights_every_pixel() {
    let scene = stick_scene(
        "board.3V3",
        r#""r1": { "type": "resistor-axial", "resistance": "330ohm" },"#,
        r#"["board.GPIO4", "r1.a"], ["r1.b", "stick.DIN"]"#,
    );
    stick_frames("esp32s3-stock-neopixel", &scene);
}

/// An unpowered stick, at 0 V or with its 5V pin open, reads nothing, and GPIO4's 3.3 V high
/// passes DIN's rating of VDD + 0.5 V. That warns once, the sketch sends both frames, and
/// nothing latches.
#[test]
fn an_unpowered_stick_on_s3_warns_its_rating_and_latches_nothing() {
    for (scene, why) in [
        (
            stick_scene("board.GND", "", r#"["board.GPIO4", "stick.DIN"]"#),
            "0 V",
        ),
        (
            stick_scene("board.GND", "", r#"["board.GPIO4", "stick.DIN"]"#)
                .replace(r#"["board.GND", "stick.5V"],"#, ""),
            "open",
        ),
    ] {
        let (project, mut live, warning) = expect_link_levels(
            "esp32s3-stock-neopixel",
            &scene,
            &[
                r#"step --until serial contains "first""#,
                r#"step --until serial contains "second""#,
                "step 1ms",
            ],
        );
        assert!(warning.contains("stick.DIN"), "{why}: {warning}");
        assert!(
            warning.contains("its input rating takes"),
            "{why}: {warning}"
        );
        all_dark(&mut live, project.path(), why);
    }
}

const MS: u64 = 1_000_000_000;
const US: u64 = 1_000_000;
const TICK: u64 = 2_084;

/// `ledcAttach(18, 50, 14)`, then `ledcWrite` of 1.0, 1.5 and 2.0 ms of the 20 ms period, each
/// for 200 ms: 819, 1228 and 1638 of 16384 steps.
#[test]
fn a_stock_servo_signal_is_50_hz_with_its_pulse_widths() {
    let (project, mut live) = open("esp32s3-stock-servo");
    let path = project.path();
    for (until, duty) in [("1000", 819), ("1500", 1228), ("2000", 1638)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "pulse {until}""#),
        );
        let (period, high_ps) = cycle(&mut live, path);
        assert!(near(period, 20 * MS, 1), "{until}: period {period} ps");
        let want = high(20 * MS, duty, 14);
        assert!(
            near(high_ps, want, TICK),
            "{until}: high {high_ps} ps, want {want}"
        );
    }
    run(&mut live, path, "expect no diagnostics");
}

/// ESP32Servo 6.0.0's `servo.attach(18)` puts GPIO18 on MCPWM0's PWM0A, its timer at 1 MHz
/// and a 20 ms period. `servo.write` of 0, 90 and 180 degrees maps them to 544, 1472 and
/// 2400 us, then to 27, 75 and 122 of 1024 steps, and IDF's `mcpwm_set_duty` to compare
/// values of 527, 1464 and 2382 of the 20000 counts, each a microsecond high. The SG90 then
/// turns to each angle within its 500 ms.
#[test]
fn a_stock_esp32servo_sketch_turns_the_servo_through_mcpwm() {
    let (project, mut live) = open("esp32s3-stock-esp32servo");
    let path = project.path();
    let steps = [
        ("0", 527, "expect @servo.angle < 5deg"),
        ("90", 1464, "expect @servo.angle > 88deg"),
        ("180", 2382, "expect @servo.angle > 175deg"),
    ];
    for (angle, us, near_angle) in steps {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "angle {angle}""#),
        );
        let (period, high_ps) = cycle(&mut live, path);
        assert!(near(period, 20 * MS, TICK), "{angle}: period {period} ps");
        assert!(
            near(high_ps, us * US, TICK),
            "{angle}: high {high_ps} ps, want {us} us"
        );
        run(&mut live, path, "step 400ms");
        run(&mut live, path, near_angle);
    }
    run(&mut live, path, "expect no diagnostics");
}

/// `analogWrite(18, 128)` at the core's defaults, 1 kHz and 8 bits: half of each 1 ms period.
#[test]
fn a_stock_analog_write_is_1_khz_at_half_duty() {
    let (project, mut live) = open("esp32s3-stock-analogwrite");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "ready""#);
    let (period, high_ps) = cycle(&mut live, path);
    assert!(near(period, MS, 1), "period {period} ps");
    assert!(near(high_ps, 500 * US, 1), "high {high_ps} ps");
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcAttach(18, 5000, 8)`, then a `ledcWrite` 5 steps brighter every 30 ms. Each cycle's
/// high time is a multiple of 5 of the 256 steps of 200 us, and it grows.
#[test]
fn a_stock_fade_raises_its_duty_over_time() {
    let (project, mut live) = open("esp32s3-stock-fade");
    let path = project.path();
    let mut duties = Vec::new();
    for at in ["70ms", "130ms"] {
        run(&mut live, path, &format!("step {at}"));
        let (period, high_ps) = cycle(&mut live, path);
        assert!(near(period, 200 * US, 1), "period {period} ps");
        let duty = (1..256)
            .find(|&duty| near(high_ps, high(200 * US, duty, 8), TICK))
            .unwrap_or_else(|| panic!("high {high_ps} ps is no step"));
        assert_eq!(duty % 5, 0, "duty {duty}");
        duties.push(duty);
    }
    assert!(duties[0] > 0 && duties[1] > duties[0], "{duties:?}");
    run(&mut live, path, "expect no diagnostics");
}

/// `Wire.begin()` on the default pins, SDA on GPIO8 and SCL on GPIO9, with nothing on the bus.
#[test]
fn a_stock_wire_begin_raises_no_diagnostic() {
    play(
        "esp32s3-stock-wire",
        &[
            "step 300ms",
            r#"expect serial contains "ready""#,
            "expect no diagnostics",
        ],
    );
}

/// Adafruit SSD1306 and GFX draw a frame and "orbe" on the module. `display()` writes the frame
/// in I2C transactions longer than the 32-byte FIFO.
#[test]
fn a_stock_adafruit_ssd1306_sketch_draws_on_the_oled() {
    play(
        "esp32s3-stock-oled",
        &[
            r#"step --until serial contains "drawn" --timeout 1s"#,
            "expect @oled.display.screen shows oled.screen",
            "expect no diagnostics",
        ],
    );
}

/// One Wire write of 65 bytes and one read of 40, each one transaction over the 32-byte FIFO.
/// The write lights GDDRAM page 0's first 64 columns, which the power-on scan puts at the
/// glass's bottom right. The module answers the read with the released line, 0xFF, and its
/// warning that it takes no reads is the run's only diagnostic.
#[test]
fn a_stock_wire_write_and_read_run_past_the_fifo() {
    let (project, mut live) = open("esp32s3-stock-wirelong");
    let path = project.path();
    for line in [
        r#"step --until serial contains "read" --timeout 1s"#,
        r#"expect serial contains "init 0""#,
        r#"expect serial contains "wrote 0""#,
        r#"expect serial contains "read 40 ff 40""#,
        "expect @oled.display.screen shows wirelong.screen",
    ] {
        run(&mut live, path, line);
    }
    let command = Command::parse("snapshot", path).unwrap().unwrap();
    let text = live.run(&command).text();
    let found: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("warning[") || line.starts_with("error["))
        .collect();
    assert_eq!(found.len(), 1, "{text}");
    assert!(
        found[0].starts_with("warning[chip.unmodeled_feature] oled.display")
            && found[0].contains("feature read"),
        "{text}"
    );
}

/// `tone(4, 1000); delay(50); noTone(4);` toggles GPIO4 at 1 kHz and then leaves it steady low.
#[test]
fn a_stock_tone_and_notone_toggle_at_1_khz_then_stop_low() {
    let (project, mut live) = open("esp32s3-stock-tone");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "tone""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, MS, 1), "period {period} ps");
    let want = high(MS, 0x1ff, 10);
    assert!(near(high_ps, want, TICK), "high {high_ps} ps, want {want}");
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "step 10ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcAttach(4, 5000, 10)` drives 5 kHz PWM, then `ledcDetach(4)` returns GPIO4 to plain GPIO.
#[test]
fn a_stock_ledc_detach_returns_the_pin_to_plain_gpio() {
    let (project, mut live) = open("esp32s3-stock-ledcdetach");
    let path = project.path();
    run(
        &mut live,
        path,
        r#"step --until serial contains "attached""#,
    );
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 200 * US, 1), "period {period} ps");
    assert!(near(high_ps, 100 * US, TICK), "high {high_ps} ps");
    run(
        &mut live,
        path,
        r#"step --until serial contains "gpio high""#,
    );
    run(&mut live, path, "step 2ms");
    run(&mut live, path, "expect @board.GPIO4 high");
    run(
        &mut live,
        path,
        r#"step --until serial contains "gpio low""#,
    );
    run(&mut live, path, "step 2ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcFade(4, 0, 1023, 100)` ramps duty from 0 to full over ~102.4 ms (512 steps of +2 at
/// 5 kHz, 10 bits), then `ledcFadeWithInterrupt(4, 1023, 0, 100, onFadeDone)` ramps back down
/// to 0 and runs the fade-end callback.
#[test]
fn a_stock_ledc_fade_ramps_duty_and_fires_its_callback() {
    let (project, mut live) = open("esp32s3-stock-ledcfade");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "fade1""#);
    // At 5 kHz (200 us period) and 10 bits (1024 steps), IDF programs scale=2, cycle=1, step=512
    // so duty increases by 2 every 200 us (10 steps/ms). Sample three points along the ramp.
    let mut prev = 0u64;
    let mut prev_t = 0u64;
    for step_by in ["25ms", "25ms", "25ms"] {
        run(&mut live, path, &format!("step {step_by}"));
        edge_on(&mut live, path, "GPIO4", "low");
        let rise = edge_on(&mut live, path, "GPIO4", "high");
        let fall = edge_on(&mut live, path, "GPIO4", "low");
        let next = edge_on(&mut live, path, "GPIO4", "high");
        let period = next - rise;
        let high_ps = fall - rise;
        assert!(near(period, 200 * US, 1), "period {period} ps");
        let duty = (1..1024)
            .find(|&d| near(high_ps, high(200 * US, d, 10), TICK))
            .unwrap_or_else(|| panic!("high {high_ps} ps is no 10-bit step"));
        assert_eq!(duty % 2, 0, "scale=2 leaves even duties, got {duty}");
        if prev_t != 0 {
            // Each 200 us cycle adds 2 to duty.
            let cycles = (rise - prev_t + 100 * US) / (200 * US);
            assert_eq!(
                duty,
                prev + 2 * cycles,
                "TRM fade step math: prev {prev} + 2 * {cycles} cycles != {duty}"
            );
        }
        prev = duty;
        prev_t = rise;
    }
    assert!(prev > 600 && prev < 900, "75 ms sample {prev}");
    run(&mut live, path, r#"step --until serial contains "duty1""#);
    run(&mut live, path, r#"expect serial contains "duty1 1024""#);
    run(&mut live, path, "expect @board.GPIO4 high");

    run(&mut live, path, r#"step --until serial contains "fade2""#);
    // Fading down from 1024 -> 0: IDF starts at 1023 with scale=2, cycle=1, step=511, then
    // finishes the remainder 1 -> 0 in the ISR. Sample two points on the ramp down.
    let mut prev_down = 0u64;
    let mut prev_down_t = 0u64;
    for step_by in ["30ms", "30ms"] {
        run(&mut live, path, &format!("step {step_by}"));
        edge_on(&mut live, path, "GPIO4", "low");
        let rise = edge_on(&mut live, path, "GPIO4", "high");
        let fall = edge_on(&mut live, path, "GPIO4", "low");
        let next = edge_on(&mut live, path, "GPIO4", "high");
        let period = next - rise;
        let high_ps = fall - rise;
        assert!(near(period, 200 * US, 1), "down period {period} ps");
        let duty = (1..1024)
            .find(|&d| near(high_ps, high(200 * US, d, 10), TICK))
            .unwrap_or_else(|| panic!("down high {high_ps} ps is no 10-bit step"));
        assert_eq!(duty % 2, 1, "1023 - 2*k leaves odd duties, got {duty}");
        if prev_down_t != 0 {
            let cycles = (rise - prev_down_t + 100 * US) / (200 * US);
            assert_eq!(
                duty + 2 * cycles,
                prev_down,
                "TRM down fade step math: {prev_down} - 2 * {cycles} cycles != {duty}"
            );
        }
        prev_down = duty;
        prev_down_t = rise;
    }
    run(
        &mut live,
        path,
        r#"step --until serial contains "done 1 duty2 0""#,
    );
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, "expect no diagnostics");
}

/// `tone(4, 1000)`, `delay`, `noTone(4)`, `delay`, `tone(4, 2500)`: GPIO4 runs 1 kHz, goes quiet,
/// then runs 2.5 kHz at 50% duty.
#[test]
fn a_stock_tone_notone_and_second_tone_change_frequency() {
    let (project, mut live) = open("esp32s3-stock-tonerestart");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "tone1""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, MS, 1), "tone1 period {period} ps");
    let want = high(MS, 0x1ff, 10);
    assert!(
        near(high_ps, want, TICK),
        "tone1 high {high_ps} ps, want {want}"
    );
    run(&mut live, path, r#"step --until serial contains "quiet""#);
    run(&mut live, path, "step 5ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, "step 5ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, r#"step --until serial contains "tone2""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 400 * US, 1), "tone2 period {period} ps");
    let want = high(400 * US, 0x1ff, 10);
    assert!(
        near(high_ps, want, TICK),
        "tone2 high {high_ps} ps, want {want}"
    );
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcAttach(4, 5000, 10)`, `ledcWrite(4, 512)`, `ledcDetach(4)`, `ledcAttach(4, 2000, 8)`,
/// `ledcWrite(4, 64)`: GPIO4 ends at 2 kHz duty 64/256.
#[test]
fn a_stock_ledc_detach_and_reattach_updates_frequency_and_resolution() {
    let (project, mut live) = open("esp32s3-stock-ledcreattach");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "first""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 200 * US, 1), "first period {period} ps");
    let want = high(200 * US, 512, 10);
    assert!(
        near(high_ps, want, TICK),
        "first high {high_ps} ps, want {want}"
    );
    run(
        &mut live,
        path,
        r#"step --until serial contains "detached""#,
    );
    run(&mut live, path, "step 2ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, r#"step --until serial contains "second""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 500 * US, 1), "second period {period} ps");
    let want = high(500 * US, 64, 8);
    assert!(
        near(high_ps, want, TICK),
        "second high {high_ps} ps, want {want}"
    );
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcFadeWithInterrupt(4, 0, 200, 400, onFadeDone)` followed by `ledcDetach(4)` mid-fade stops
/// the fade, returns GPIO4 to plain GPIO, and fires no fade-end callback even after reattaching.
#[test]
fn a_stock_ledc_detach_mid_fade_stops_fade_returns_gpio_and_fires_no_callback() {
    let (project, mut live) = open("esp32s3-stock-ledcfadedetach");
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "fading""#);
    run(&mut live, path, "step 20ms");
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 200 * US, 1), "fade period {period} ps");
    let duty = (1..200)
        .find(|&d| near(high_ps, high(200 * US, d, 10), TICK))
        .unwrap_or_else(|| panic!("mid-fade high {high_ps} ps is no 10-bit step in 1..200"));
    assert!(duty > 0 && duty < 200, "mid-fade duty {duty}");
    run(
        &mut live,
        path,
        r#"step --until serial contains "gpio high""#,
    );
    run(&mut live, path, "step 5ms");
    run(&mut live, path, "expect @board.GPIO4 high");
    run(
        &mut live,
        path,
        r#"step --until serial contains "gpio low""#,
    );
    run(&mut live, path, "step 5ms");
    run(&mut live, path, "expect @board.GPIO4 low");
    run(
        &mut live,
        path,
        r#"step --until serial contains "after_detach 0""#,
    );
    run(
        &mut live,
        path,
        r#"step --until serial contains "reattached""#,
    );
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 500 * US, 1), "reattach period {period} ps");
    let want = high(500 * US, 64, 8);
    assert!(
        near(high_ps, want, TICK),
        "reattach high {high_ps} ps, want {want}"
    );
    run(
        &mut live,
        path,
        r#"step --until serial contains "after_wait 0" --timeout 1s"#,
    );
    run(&mut live, path, "expect no diagnostics");
}

/// A four-note melody loop with `tone()` and `noTone()` plays each note at its frequency on GPIO4.
#[test]
fn a_stock_melody_plays_each_note_at_its_frequency() {
    let (project, mut live) = open("esp32s3-stock-melody");
    let path = project.path();
    for (i, freq) in [(0, 262u64), (1, 330), (2, 392), (3, 523)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "note {i} {freq}""#),
        );
        let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
        let got_hz = (1_000_000_000_000 + period / 2) / period;
        assert!(
            got_hz.abs_diff(freq) <= 1,
            "note {i}: got {got_hz} Hz, want {freq} Hz (period {period} ps)"
        );
        let want = high(period, 0x1ff, 10);
        assert!(
            near(high_ps, want, TICK),
            "note {i}: high {high_ps} ps, want {want}"
        );
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "rest {i}""#),
        );
        run(&mut live, path, "step 3ms");
        run(&mut live, path, "expect @board.GPIO4 low");
    }
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// The chip's draw holds the 3.3 V rail 0.13 mV under where it sits without it, so GPIO14's 2/3
/// divider reads 2199.816 mV, 7 uV under the step from code 2430 to 2431.
#[test]
fn a_stock_sketch_configures_rtc_pads_with_no_diagnostics() {
    play(
        "esp32s3-stock-rtcio",
        &[
            "step 300ms",
            r#"expect serial contains "adc 1779 1178 2430 spi ff""#,
            r#"expect serial contains "ready""#,
            "expect @board.GPIO7 high",
            "expect @board.GPIO8 high",
            "expect @board.GPIO10 high",
            "expect @board.GPIO15 high",
            "expect @board.GPIO17 high",
            "expect @board.GPIO21 high",
            "expect no diagnostics",
        ],
    );
}

/// Opens `fixture` with `scene` replacing its `scene.jsonc`. A stick below its 3.7 V minimum
/// supply, from 3.3 V or unpowered, warns `rating.supply_low` on its pixels, an unpowered one
/// warns `rating.voltage` on the DIN the board holds above it, one with its 5V open warns
/// `scene.unconnected`, and nothing else may warn.
fn open_scene(fixture: &str, scene: &str) -> (tempfile::TempDir, Live) {
    let project = project(fixture);
    fs::write(project.path().join("scene.jsonc"), scene).unwrap();
    let mut live = Live::new("t", Files::disk());
    let Data::Opened { diagnostics, .. } = run(&mut live, project.path(), "open") else {
        panic!("open opened nothing");
    };
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.accepted().is_some()
                || ["rating.supply_low", "rating.voltage", "scene.unconnected"]
                    .contains(&diagnostic.code.as_str())
                    && diagnostic.json["refs"][0]
                        .as_str()
                        .is_some_and(|pin| pin.starts_with("stick."))),
        "{diagnostics:?}"
    );
    (project, live)
}

/// Steps up to 300 ms and asserts the run faults with `chip.link_unsupported`, returning both
/// the failed `step` text and the following `snapshot` text that a user sees.
fn expect_link_unsupported(fixture: &str, scene: &str) -> (String, String) {
    let (project, mut live) = open_scene(fixture, scene);
    let path = project.path();
    let step = Command::parse("step 300ms", path).unwrap().unwrap();
    let reply = live.run(&step);
    assert!(
        !reply.ok(),
        "expected step to fault with chip.link_unsupported, but it succeeded:\n{}",
        reply.text()
    );
    let step_text = reply.text();
    assert!(
        step_text.contains("chip.link_unsupported"),
        "step text:\n{step_text}"
    );
    let snapshot = Command::parse("snapshot", path).unwrap().unwrap();
    let snap_text = live.run(&snapshot).text();
    assert!(
        snap_text.contains("error[chip.link_unsupported]"),
        "snapshot text:\n{snap_text}"
    );
    (step_text, snap_text)
}

/// Runs each of `steps`, each of which succeeds, and asserts the snapshot then holds one
/// `chip.link_levels` warning and no error, returning the project, the session and that line.
fn expect_link_levels(
    fixture: &str,
    scene: &str,
    steps: &[&str],
) -> (tempfile::TempDir, Live, String) {
    let (project, mut live) = open_scene(fixture, scene);
    let path = project.path();
    for step in steps {
        let reply = live.run(&Command::parse(step, path).unwrap().unwrap());
        assert!(reply.ok(), "{step} failed:\n{}", reply.text());
    }
    let snap_text = live
        .run(&Command::parse("snapshot", path).unwrap().unwrap())
        .text();
    assert!(!snap_text.contains("error["), "snapshot text:\n{snap_text}");
    let warnings: Vec<&str> = snap_text
        .lines()
        .filter(|line| line.starts_with("warning[chip.link_levels]"))
        .collect();
    let [warning] = warnings[..] else {
        panic!("expected one chip.link_levels warning:\n{snap_text}");
    };
    let warning = warning.to_string();
    (project, live, warning)
}

#[test]
fn a_stock_neopixel_through_a_capacitor_stops_with_link_unsupported() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "c1": { "type": "capacitor-ceramic-disc", "capacitance": "1nF" },
        "stick": { "type": "neopixel-stick-8" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.GPIO4", "stick.DIN"],
        ["board.GPIO4", "c1.a"],
        ["c1.b", "board.GND"],
        ["board.3V3", "stick.5V"],
        ["board.GND", "stick.GND"]
      ],
      "ground": "board.GND"
    }"#;
    let (step_text, snap_text) = expect_link_unsupported("esp32s3-stock-neopixel", scene);
    // The sketch prints `first` once the pixels latch. A margin warning's `first sign:` line
    // is not that.
    assert!(
        !snap_text
            .lines()
            .any(|line| line.contains("first") && !line.trim_start().starts_with("first sign:")),
        "{snap_text}"
    );
    for text in [&step_text, &snap_text] {
        assert!(text.contains("board.GPIO4"), "{text}");
        assert!(text.contains("RMT"), "{text}");
        assert!(text.contains("c1."), "{text}");
        assert!(
            text.contains(
                "the data line may carry only resistors between the pin and the pixel's data input"
            ),
            "{text}"
        );
    }
}

#[test]
fn a_stock_neopixel_through_a_bss138_level_shifter_stops_with_link_unsupported() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "shifter": { "type": "bss138-level-shifter" },
        "stick": { "type": "neopixel-stick-8" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.3V3", "shifter.LV"],
        ["board.5V", "shifter.HV"],
        ["board.5V", "stick.5V"],
        ["board.GND", "shifter.GND"],
        ["board.GND", "stick.GND"],
        ["board.GPIO4", "shifter.LV1"],
        ["shifter.HV1", "stick.DIN"]
      ],
      "ground": "board.GND"
    }"#;
    let (step_text, snap_text) = expect_link_unsupported("esp32s3-stock-neopixel", scene);
    // The sketch prints `first` once the pixels latch. A margin warning's `first sign:` line
    // is not that.
    assert!(
        !snap_text
            .lines()
            .any(|line| line.contains("first") && !line.trim_start().starts_with("first sign:")),
        "{snap_text}"
    );
    for text in [&step_text, &snap_text] {
        assert!(text.contains("board.GPIO4"), "{text}");
        assert!(text.contains("RMT"), "{text}");
        assert!(text.contains("shifter."), "{text}");
        assert!(
            text.contains(
                "the data line may carry only resistors between the pin and the pixel's data input"
            ),
            "{text}"
        );
    }
}

#[test]
fn a_stock_neopixel_with_a_pull_down_resistor_still_works() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "rpd": { "type": "resistor-axial", "resistance": "10k" },
        "stick": { "type": "neopixel-stick-8" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.GPIO4", "stick.DIN"],
        ["board.GPIO4", "rpd.a"],
        ["rpd.b", "board.GND"],
        ["board.3V3", "stick.5V"],
        ["board.GND", "stick.GND"]
      ],
      "ground": "board.GND"
    }"#;
    let (project, mut live) = open_scene("esp32s3-stock-neopixel", scene);
    let path = project.path();
    run(&mut live, path, r#"step --until serial contains "first""#);
    run(&mut live, path, "step 1ms");
    for (k, color) in FIRST.iter().enumerate() {
        run(
            &mut live,
            path,
            &format!("expect @stick.px{} {color}", k + 1),
        );
    }
    only_supply_low(&mut live, path);
}

#[test]
fn a_stock_spi_loopback_stops_with_link_unsupported() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.GPIO11", "board.GPIO13"]
      ],
      "ground": "board.GND"
    }"#;
    let (step_text, snap_text) = expect_link_unsupported("esp32s3-stock-rtcio", scene);
    assert!(!snap_text.contains("ready"), "{snap_text}");
    for text in [&step_text, &snap_text] {
        assert!(text.contains("board.GPIO11"), "{text}");
        assert!(text.contains("board.GPIO13"), "{text}");
        assert!(text.contains("SPI2"), "{text}");
        assert!(
            text.contains("runs hardware SPI only into parts that take SPI directly"),
            "{text}"
        );
        assert!(text.contains("shiftOut or bit-banged SPI"), "{text}");
    }
}

#[test]
fn a_stock_spi_into_hc595_stops_with_link_unsupported() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "sr": { "type": "hc595-dip16" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.3V3", "sr.VCC"],
        ["board.3V3", "sr.SRCLR"],
        ["board.GND", "sr.GND"],
        ["board.GND", "sr.OE"],
        ["board.GPIO11", "sr.SER"],
        ["board.GPIO12", "sr.SRCLK"],
        ["board.GPIO10", "sr.RCLK"]
      ],
      "ground": "board.GND"
    }"#;
    let (step_text, snap_text) = expect_link_unsupported("esp32s3-stock-rtcio", scene);
    assert!(!snap_text.contains("ready"), "{snap_text}");
    for text in [&step_text, &snap_text] {
        assert!(text.contains("SPI2"), "{text}");
        assert!(
            text.contains("board.GPIO12") || text.contains("board.GPIO11"),
            "{text}"
        );
        assert!(
            text.contains("sr.SRCLK") || text.contains("sr.SER"),
            "{text}"
        );
        assert!(
            text.contains("runs hardware SPI only into parts that take SPI directly"),
            "{text}"
        );
        assert!(text.contains("shiftOut or bit-banged SPI"), "{text}");
    }
}

/// Five `tone(4, f, 200)` notes back to back with no `noTone()` between play each note's
/// frequency on GPIO4 at 50% duty.
#[test]
fn a_stock_tone_melody_without_notone_plays_each_note() {
    let (project, mut live) = open("esp32s3-stock-tonemelody");
    let path = project.path();
    for (i, freq) in [(0, 262u64), (1, 294), (2, 330), (3, 349), (4, 392)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "note {i} {freq}""#),
        );
        let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
        let got_hz = (1_000_000_000_000 + period / 2) / period;
        assert!(
            got_hz.abs_diff(freq) <= 1,
            "note {i}: got {got_hz} Hz, want {freq} Hz (period {period} ps)"
        );
        let want = high(period, 0x1ff, 10);
        assert!(
            near(high_ps, want, TICK),
            "note {i}: high {high_ps} ps, want {want}"
        );
    }
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcAttach(4, 1000, 10)` then `ledcWriteTone(4, 440)` then `ledcWriteTone(4, 880)` plays
/// 440 Hz then 880 Hz at 50% duty on GPIO4.
#[test]
fn a_stock_ledc_write_tone_changes_frequency_while_running() {
    let (project, mut live) = open("esp32s3-stock-ledctone");
    let path = project.path();
    for (marker, freq) in [("tone440", 440u64), ("tone880", 880)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "{marker}""#),
        );
        let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
        let got_hz = (1_000_000_000_000 + period / 2) / period;
        assert!(
            got_hz.abs_diff(freq) <= 1,
            "{marker}: got {got_hz} Hz, want {freq} Hz (period {period} ps)"
        );
        let want = high(period, 0x1ff, 10);
        assert!(
            near(high_ps, want, TICK),
            "{marker}: high {high_ps} ps, want {want}"
        );
    }
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcAttach(4, 1000, 10)`, `ledcWrite(4, 256)`, then `ledcChangeFrequency(4, 2000, 10)` keeps
/// 25% duty while moving GPIO4 from 1 kHz to 2 kHz.
#[test]
fn a_stock_ledc_change_frequency_keeps_duty_share_while_running() {
    let (project, mut live) = open("esp32s3-stock-ledcfreq");
    let path = project.path();
    for (marker, want_period) in [("first", MS), ("second", 500 * US)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "{marker}""#),
        );
        let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
        assert!(
            near(period, want_period, 1),
            "{marker}: period {period} ps, want {want_period}"
        );
        let want_high = high(period, 256, 10);
        assert!(
            near(high_ps, want_high, TICK),
            "{marker}: high {high_ps} ps, want {want_high}"
        );
    }
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// Two pins attached at the same frequency and resolution share one timer; `ledcChangeFrequency`
/// on one moves both pins to the new frequency while each keeps its own duty.
#[test]
fn a_stock_ledc_shared_timer_frequency_change_moves_both_pins() {
    let (project, mut live) = open("esp32s3-stock-ledcshared");
    let path = project.path();
    for (marker, want_period) in [("first", MS), ("second", 500 * US)] {
        run(
            &mut live,
            path,
            &format!(r#"step --until serial contains "{marker}""#),
        );
        for (pin, duty) in [("GPIO4", 256u64), ("GPIO5", 768)] {
            let (period, high_ps) = cycle_on(&mut live, path, pin);
            assert!(
                near(period, want_period, 1),
                "{marker} {pin}: period {period} ps, want {want_period}"
            );
            let want_high = high(period, duty, 10);
            assert!(
                near(high_ps, want_high, TICK),
                "{marker} {pin}: high {high_ps} ps, want {want_high}"
            );
        }
    }
    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// `ledcChangeFrequency` changing resolution across active duties:
/// - 10 to 8 bits with duty 256 (>= 2^8): `DUTY_R` stays 256 and GPIO4 holds steady high with no
///   falling edges (TRM v1.8 35.3.3).
/// - 10 to 8 bits with duty 200: 200/256 at 2000 Hz.
/// - 8 to 13 bits with duty 64: 64/8192 at 400 Hz.
#[test]
fn a_stock_ledc_resolution_change_holds_high_at_or_above_steps_and_rescales_below() {
    let (project, mut live) = open("esp32s3-stock-ledcres");
    let path = project.path();

    // p1: 1000 Hz, 10 bits, duty 256 -> 1 ms period, 250 us high.
    run(&mut live, path, r#"step --until serial contains "p1""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, MS, 1), "p1 period {period} ps");
    assert!(
        near(high_ps, high(MS, 256, 10), TICK),
        "p1 high {high_ps} ps"
    );

    // p2: ledcChangeFrequency(4, 2000, 8) leaves duty 256 >= 2^8 -> steady high, no fall.
    run(&mut live, path, r#"step --until serial contains "p2 256""#);
    run(&mut live, path, "expect @board.GPIO4 high");
    assert_eq!(
        try_edge_on(&mut live, path, "GPIO4", "low", 15),
        None,
        "p2 expected steady high with no falling edge for 15 ms"
    );
    run(&mut live, path, "expect @board.GPIO4 high");

    // p3: back to 1000 Hz, 10 bits, duty 200 -> 1 ms period, 200/1024 high.
    run(&mut live, path, r#"step --until serial contains "p3""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, MS, 1), "p3 period {period} ps");
    assert!(
        near(high_ps, high(MS, 200, 10), TICK),
        "p3 high {high_ps} ps"
    );

    // p4: 10 to 8 bits with duty 200 -> 2000 Hz (500 us period), 200/256 high.
    run(&mut live, path, r#"step --until serial contains "p4""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 500 * US, 1), "p4 period {period} ps");
    assert!(
        near(high_ps, high(500 * US, 200, 8), TICK),
        "p4 high {high_ps} ps"
    );

    // p5: 8 to 13 bits with duty 64 -> 400 Hz (2.5 ms period), 64/8192 high.
    run(&mut live, path, r#"step --until serial contains "p5""#);
    let (period, high_ps) = cycle_on(&mut live, path, "GPIO4");
    assert!(near(period, 2500 * US, 1), "p5 period {period} ps");
    assert!(
        near(high_ps, high(2500 * US, 64, 13), TICK),
        "p5 high {high_ps} ps"
    );

    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect no diagnostics");
}

/// Returns the picosecond `pin` reaches `level` within `timeout_ms`, or `None` on timeout.
fn try_edge_on(
    live: &mut Live,
    project: &Path,
    pin: &str,
    level: &str,
    timeout_ms: u32,
) -> Option<u64> {
    let line = format!("step --until @board.{pin} {level} --timeout {timeout_ms}ms");
    let command = Command::parse(&line, project).unwrap().unwrap();
    let reply = live.run(&command);
    if reply.ok() {
        let Data::Stepped(stepped) = reply.data else {
            panic!("{line} did not step");
        };
        match stepped.met {
            Some(Met::Edge(ps) | Met::At(ps)) => Some(ps),
            met => panic!("{line}: {met:?}"),
        }
    } else {
        assert!(
            reply.text().contains("did not hold within"),
            "{line}: unexpected failure: {}",
            reply.text()
        );
        None
    }
}

/// Collects every `(rise_ps, fall_ps)` pulse on `pin`, waiting up to `start_ms` for the first rise
/// and stopping once `pin` stays low for `quiet_ms`.
fn collect_pulses(
    live: &mut Live,
    project: &Path,
    pin: &str,
    start_ms: u32,
    quiet_ms: u32,
) -> Vec<(u64, u64)> {
    let mut pulses = Vec::new();
    let mut wait = start_ms;
    while let Some(rise) = try_edge_on(live, project, pin, "high", wait) {
        let fall = try_edge_on(live, project, pin, "low", 5)
            .unwrap_or_else(|| panic!("pulse starting at {rise} ps did not fall"));
        pulses.push((rise, fall));
        wait = quiet_ms;
    }
    pulses
}

/// 1 ms `tone()` notes at 4000 Hz (divider 2500, 250 us), 8000 Hz (divider 1250, 125 us) and
/// 4321 Hz (divider 2314, 231.4 us) back to back and spaced by `delay(2)`: every full period
/// inside each note matches the timer divider's exact period and 511/1024 duty.
#[test]
fn a_stock_1ms_tone_notes_hold_exact_divider_periods() {
    let (project, mut live) = open("esp32s3-stock-tonefast");
    let path = project.path();

    // Back-to-back 1 ms burst: tone(4, 4000, 1); tone(4, 8000, 1); tone(4, 4321, 1);
    run(&mut live, path, r#"step --until serial contains "burst""#);
    let burst = collect_pulses(&mut live, path, "GPIO4", 5, 3);
    assert!(burst.len() >= 12, "burst pulses: {burst:?}");

    let p4000 = 250 * US;
    let p8000 = 125 * US;
    let p4321 = 231_400_000u64; // 40 MHz / (2314 / 256 * 1024) = 4321.521 Hz
    let mut c4000 = 0usize;
    let mut c8000 = 0usize;
    let mut c4321 = 0usize;
    let mut transitions = 0usize;
    for pair in burst.windows(2) {
        let (r0, f0) = pair[0];
        let (r1, _) = pair[1];
        let period = r1 - r0;
        let high_ps = f0 - r0;
        if near(period, p4000, 1) {
            assert_eq!(c8000 + c4321, 0, "4000 Hz after later note");
            assert!(
                near(high_ps, high(p4000, 0x1ff, 10), TICK),
                "4000 Hz high {high_ps}"
            );
            c4000 += 1;
        } else if near(period, p8000, 1) {
            assert_eq!(c4321, 0, "8000 Hz after 4321 Hz");
            assert!(
                near(high_ps, high(p8000, 0x1ff, 10), TICK),
                "8000 Hz high {high_ps}"
            );
            c8000 += 1;
        } else if near(period, p4321, 1) {
            assert!(
                near(high_ps, high(p4321, 0x1ff, 10), TICK),
                "4321 Hz high {high_ps}"
            );
            c4321 += 1;
        } else {
            // Only boundary pulses at the two note switches may differ from the exact divider period
            // (a merged high or the 37.5 ns RST pulse width from ledc_ll_timer_rst).
            transitions += 1;
            assert!(
                high_ps >= high(p8000, 0x1ff, 10) - TICK,
                "unexpected runt high {high_ps} ps in transition {pair:?}"
            );
        }
    }
    assert!(c4000 >= 2, "4000 Hz full periods: {c4000}");
    assert!(c8000 >= 5, "8000 Hz full periods: {c8000}");
    assert!(c4321 >= 3, "4321 Hz full periods: {c4321}");
    assert!(
        transitions <= 3,
        "at most 3 boundary pulses across 2 note switches, got {transitions}"
    );

    // Spaced 1 ms notes with delay(2) between them: every intra-note period matches its divider.
    run(&mut live, path, r#"step --until serial contains "spaced""#);
    let spaced = collect_pulses(&mut live, path, "GPIO4", 5, 3);
    let mut s4000 = 0usize;
    let mut s8000 = 0usize;
    let mut s4321 = 0usize;
    for pair in spaced.windows(2) {
        let (r0, f0) = pair[0];
        let (r1, _) = pair[1];
        let period = r1 - r0;
        if period > MS {
            continue; // silent gap between spaced notes
        }
        let high_ps = f0 - r0;
        if near(period, p4000, 1) {
            assert_eq!(s8000 + s4321, 0, "spaced 4000 Hz after later note");
            assert!(
                near(high_ps, high(p4000, 0x1ff, 10), TICK),
                "spaced 4000 Hz high {high_ps}"
            );
            s4000 += 1;
        } else if near(period, p8000, 1) {
            assert_eq!(s4321, 0, "spaced 8000 Hz after 4321 Hz");
            assert!(
                near(high_ps, high(p8000, 0x1ff, 10), TICK),
                "spaced 8000 Hz high {high_ps}"
            );
            s8000 += 1;
        } else if near(period, p4321, 1) {
            assert!(
                near(high_ps, high(p4321, 0x1ff, 10), TICK),
                "spaced 4321 Hz high {high_ps}"
            );
            s4321 += 1;
        } else {
            panic!("spaced intra-note period {period} ps matches no divider: {pair:?}");
        }
    }
    assert!(s4000 >= 2, "spaced 4000 Hz full periods: {s4000}");
    assert!(s8000 >= 2, "spaced 8000 Hz full periods: {s8000}");
    assert!(s4321 >= 1, "spaced 4321 Hz full periods: {s4321}");

    run(&mut live, path, r#"step --until serial contains "done""#);
    run(&mut live, path, "expect @board.GPIO4 low");
    run(&mut live, path, "expect no diagnostics");
}

/// Scanner, 1-byte write, 200-byte write, 6-byte read and 40-byte read to an absent address 0x3C
/// at 100 kHz and 400 kHz on a bus with pull-ups only. On stock Arduino-ESP32 3.3.12, the 0-byte
/// probe calls `i2c_master_probe` (returning `ESP_ERR_NOT_FOUND` -> 2), non-zero writes call
/// `i2c_master_transmit` (returning `ESP_ERR_INVALID_STATE` -> 4), and `requestFrom` returns 0.
#[test]
fn a_stock_wire_nack_sketch_returns_expected_codes_on_an_empty_bus() {
    play(
        "esp32s3-stock-wirenack",
        &[
            r#"step --until serial contains "done" --timeout 1s"#,
            r#"expect serial contains "k100 scan 2 w1 4 w200 4 r6 0 r40 0""#,
            r#"expect serial contains "k400 scan 2 w1 4 w200 4 r6 0 r40 0""#,
            "expect no diagnostics",
        ],
    );
}

/// With an OLED wired at 0x3C, probing, writing (1 byte and 200 bytes) and reading (6 and 40
/// bytes) absent address 0x3D at 100 kHz and 400 kHz returns the expected NACK codes and leaves
/// I2C0 ready to scan, initialize and draw to the real OLED at 0x3C.
#[test]
fn a_stock_wire_nack_with_a_device_at_another_address_still_talks_to_the_oled() {
    play(
        "esp32s3-stock-wirenackother",
        &[
            r#"step --until serial contains "oled scan 0 init 0 wrote 0" --timeout 1s"#,
            r#"expect serial contains "k100 scan 2 w1 4 w200 4 r6 0 r40 0""#,
            r#"expect serial contains "k400 scan 2 w1 4 w200 4 r6 0 r40 0""#,
            "expect @oled.display.screen shows wirenackother.screen",
            "expect no diagnostics",
        ],
    );
}

/// Stock Adafruit_SSD1306 `display.begin(SSD1306_SWITCHCAPVCC, 0x3C)` and `display.display()` on
/// a bus with pull-ups only (no OLED). `Adafruit_SSD1306::begin()` only returns false on malloc
/// failure, and `display.display()` sends 128-byte writes at 400 kHz that must finish with NACKs
/// and no diagnostics instead of faulting with `I2C0 busy_write`.
#[test]
fn a_stock_adafruit_ssd1306_sketch_with_no_oled_finishes_with_no_diagnostics() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "r_sda": { "type": "resistor-axial", "resistance": "4.7k" },
        "r_scl": { "type": "resistor-axial", "resistance": "4.7k" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.3V3", "r_sda.a"],
        ["r_sda.b", "board.GPIO8"],
        ["board.3V3", "r_scl.a"],
        ["r_scl.b", "board.GPIO9"]
      ],
      "ground": "board.GND"
    }"#;
    let (project, mut live) = open_scene("esp32s3-stock-oled", scene);
    let path = project.path();
    run(
        &mut live,
        path,
        r#"step --until serial contains "drawn" --timeout 1s"#,
    );
    run(&mut live, path, "expect no diagnostics");
}

/// Stock sketch built with `CDCOnBoot=cdc` on Arduino-ESP32 3.3.12 prints over USB Serial/JTAG
/// CDC and lights the LED with no diagnostics.
#[test]
fn a_stock_cdc_sketch_prints_and_lights_the_led_on_core_3_3_12() {
    play(
        "esp32s3-stock-cdc",
        &[
            "step 100ms",
            "expect @led1 lit",
            r#"expect serial contains "cdc-ready""#,
            "expect no diagnostics",
        ],
    );
}

/// Same stock sketch built with `CDCOnBoot=cdc` on Arduino-ESP32 4.0.0, whose `HWCDC::begin()`
/// also enables `IN_TOKEN_REC_IN_EP1` in `INT_ENA`.
#[test]
fn a_stock_cdc_sketch_prints_and_lights_the_led_on_core_4_0_0() {
    play(
        "esp32s3-stock-cdc4",
        &[
            "step 100ms",
            "expect @led1 lit",
            r#"expect serial contains "cdc-ready""#,
            "expect no diagnostics",
        ],
    );
}

/// The `log` fixture's scene with its cable in `socket`.
fn log_scene(socket: &str) -> String {
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "board": {{ "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" }},
    "usb": {{ "type": "usb-cable-micro-b" }}
  }},
  "ground": "board.GND",
  "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "board.{socket}" }} }}
}}"#
    )
}

/// The project's `esp32s3` netlist part, and what each of its USARTs sent in the first 500 ms,
/// by USART name.
fn log_ports(dir: &Path) -> (serde_json::Value, BTreeMap<&'static str, String>) {
    let netlist = orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc"))
        .unwrap_or_else(|e| panic!("scene read failed: {e:?}"));
    let doc: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    let chip = doc["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["kind"] == "esp32s3")
        .expect("scene has an esp32s3 part")
        .clone();
    let mut session = orbe_engine::Session::open_json(netlist.json.as_bytes(), &netlist.blobs)
        .unwrap_or_else(|e| panic!("open_json failed: {e:?}"));
    let status = session.advance_to(orbe_model::Time::from_ps(500_000_000_000));
    assert_eq!(status, orbe_engine::Status::Running);
    let usarts: Vec<&'static str> = session.usarts().iter().map(|&(_, name)| name).collect();
    let mut ports: BTreeMap<&'static str, String> = BTreeMap::new();
    let (bytes, _) = session
        .serial_since(orbe_engine::SerialCursor::default())
        .expect("serial bytes");
    for byte in bytes {
        ports
            .entry(usarts[usize::from(byte.usart)])
            .or_default()
            .push(char::from(byte.byte));
    }
    (chip, ports)
}

/// How many copies of the log line `text` holds, and how many of them are whole, each
/// `E (<ms>) orbe: one line 42`. A copy that another port's bytes split counts only in the first.
fn log_lines(text: &str) -> (usize, usize) {
    let copies = text.matches("orbe:").count();
    let whole = text
        .split("E (")
        .skip(1)
        .filter(|rest| {
            rest.split_once(") ").is_some_and(|(ms, line)| {
                ms.bytes().all(|b| b.is_ascii_digit()) && line.starts_with("orbe: one line 42")
            })
        })
        .count();
    (copies, whole)
}

/// A stock sketch's `ESP_LOGE` on a DevKitC-1 with its cable in J2, the USB-UART socket, reads
/// once in serial. ESP-IDF also writes the line to its secondary console, the S3's own USB, and
/// with nothing in J4 no host starts a frame, so IDF finds no host and drops that copy, as on
/// the real board.
#[test]
fn a_stock_log_line_reads_once_with_the_cable_in_j2() {
    let (project, mut live) = open_scene("esp32s3-stock-log", &log_scene("j2"));
    let path = project.path();
    run(
        &mut live,
        path,
        r#"step --until serial contains "ready" --timeout 1s"#,
    );
    run(&mut live, path, "expect no diagnostics");
    let sent: Vec<_> = (live.serial().iter())
        .filter(|port| !port.text.is_empty())
        .map(|port| (port.port, log_lines(port.text)))
        .collect();
    assert_eq!(sent, [("UART0", (1, 1))]);

    let (chip, ports) = log_ports(path);
    assert_eq!(chip["usb_host"], false, "nothing is in J4");
    assert_eq!(ports.get("USB_SERIAL_JTAG"), None, "{ports:?}");
    assert_eq!(log_lines(&ports["UART0"]), (1, 1), "{ports:?}");
}

/// With the cable in J4, the S3's own USB socket, a host is on the console, so ESP-IDF's
/// secondary console sends the line there whole, beside UART0's copy.
#[test]
fn a_stock_log_line_reaches_the_usb_host_with_the_cable_in_j4() {
    let (project, mut live) = open_scene("esp32s3-stock-log", &log_scene("j4"));
    let path = project.path();
    run(
        &mut live,
        path,
        r#"step --until serial contains "ready" --timeout 1s"#,
    );
    run(&mut live, path, "expect no diagnostics");

    let (chip, ports) = log_ports(path);
    assert_eq!(chip.get("usb_host"), None, "a host is in J4");
    assert_eq!(log_lines(&ports["USB_SERIAL_JTAG"]), (1, 1), "{ports:?}");
    assert!(
        ports["USB_SERIAL_JTAG"].contains(") orbe: one line 42\r\n"),
        "{ports:?}"
    );
    assert_eq!(log_lines(&ports["UART0"]), (1, 1), "{ports:?}");
}

/// `Serial.read()` over USB Serial/JTAG CDC reads bytes delivered by the netlist's `console`
/// input on both Arduino-ESP32 3.3.12 and 4.0.0, with no diagnostics.
#[test]
fn a_stock_cdc_sketch_reads_console_bytes_on_both_cores() {
    for fixture in ["esp32s3-stock-cdc", "esp32s3-stock-cdc4"] {
        let dir = project(fixture);
        let netlist = orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc"))
            .unwrap_or_else(|e| panic!("{fixture}: scene read failed: {e:?}"));
        let mut doc: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
        let parts = doc["parts"].as_array_mut().unwrap();
        let mcu = parts
            .iter_mut()
            .find(|p| p["kind"] == "esp32s3")
            .expect("scene has an esp32s3 part");
        mcu["console"] = serde_json::json!([
            { "t_ps": 30_000_000_000u64, "bytes": [103] }
        ]);
        let json = serde_json::to_vec(&doc).unwrap();
        let mut session = orbe_engine::Session::open_json(&json, &netlist.blobs)
            .unwrap_or_else(|e| panic!("{fixture}: open_json failed: {e:?}"));
        let status = session.advance_to(orbe_model::Time::from_ps(100_000_000_000));
        assert_eq!(
            status,
            orbe_engine::Status::Running,
            "{fixture}: expected Running, got {status:?}"
        );
        let bytes: Vec<u8> = session
            .serial_since(orbe_engine::SerialCursor::default())
            .map(|(slice, _)| slice.iter().map(|b| b.byte).collect())
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("cdc-ready"),
            "{fixture}: missing cdc-ready in {text:?}"
        );
        assert!(
            text.contains("got 103"),
            "{fixture}: missing echoed console byte in {text:?}"
        );
        let diagnostics: Vec<_> = session
            .diagnostics()
            .into_iter()
            .filter(|d| {
                let refs: Vec<String> = d.refs().iter().map(ToString::to_string).collect();
                !netlist.refs.accepts.iter().any(|accept| {
                    accept.warning == d.code() && refs.iter().any(|r| accept.refs.contains(r))
                })
            })
            .collect();
        assert!(
            diagnostics.is_empty(),
            "{fixture}: unexpected diagnostics: {diagnostics:?}"
        );
    }
}

/// GPIO20 (USB D+) reads high from 0 ps under the USB PHY's 2.4 kohm D+ pull-up on both
/// Arduino-ESP32 3.3.12 and 4.0.0 with CDC on or off, and holds an external 10 kohm pull-down
/// resistor high (~2.66 V).
#[test]
fn gpio20_is_pulled_up_by_usb_phy_on_both_cores_and_drives_external_load() {
    for fixture in [
        "esp32s3-stock-cdc",
        "esp32s3-stock-cdc4",
        "esp32s3-stock-blink",
    ] {
        play(
            fixture,
            &[
                "expect @board.GPIO20 high",
                "step 50ms",
                "expect @board.GPIO20 high",
                "expect no diagnostics",
            ],
        );
    }

    let load_scene = r#"{
  "format": 4,
  "parts": {
    "board": {
      "type": "esp32s3-devkitc-1",
      "app": "app.bin",
      "partitions": "partitions.bin"
    },
    "usb": { "type": "usb-cable-micro-b" },
    "r_dp": { "type": "resistor-axial", "resistance": "10k" }
  },
  "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
  "wires": [
    ["board.GPIO20", "r_dp.a"],
    ["r_dp.b", "board.GND"]
  ],
  "ground": "board.GND"
}"#;
    for fixture in ["esp32s3-stock-cdc", "esp32s3-stock-cdc4"] {
        let (dir, mut live) = open_scene(fixture, load_scene);
        run(&mut live, dir.path(), "expect @board.GPIO20 high");
        run(&mut live, dir.path(), "step 50ms");
        run(&mut live, dir.path(), "expect @board.GPIO20 high");
        let reply = live.run(
            &Command::parse("get @board.GPIO20", dir.path())
                .unwrap()
                .unwrap(),
        );
        assert!(reply.ok(), "{fixture}: {}", reply.text());
        assert!(
            reply.text().contains("high"),
            "{fixture}: expected high into 10k load, got {}",
            reply.text()
        );
        run(&mut live, dir.path(), "expect no diagnostics");
    }
}

/// Copies a Block from `blocks/<name>` beside the catalog parts in a temporary repo layout so
/// scene tests can edit `scene.jsonc` without touching the repo.
fn block_project(name: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = repo();
    let block_dir = dir.path().join("blocks").join(name);
    copy_dir(&root.join("blocks").join(name), &block_dir);
    fs::copy(
        root.join("registry.jsonc"),
        dir.path().join("registry.jsonc"),
    )
    .unwrap();
    let catalog = root.join("parts");
    let mut ids: Vec<String> = fs::read_dir(&catalog)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| catalog.join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();
    for id in &ids {
        let dest = dir.path().join("parts").join(id);
        copy_dir(&catalog.join(id), &dest);
        layout::nest_uses(&catalog, &dest, &mut Vec::new());
    }
    (dir, block_dir)
}

/// Removing the 3V3-to-VCC wire from `blocks/devkitc-gy-bmp280` leaves the module's pull-ups
/// dragging SCL/SDA toward the dead rail. I2C0 raises `TIME_OUT` after `2^I2C_TIME_OUT_VALUE`
/// cycles, Wire returns an error, `bmp.begin()` fails, and the stock Adafruit_BMP280 sketch prints
/// its own missing-sensor message instead of faulting the simulator.
#[test]
fn an_unpowered_gy_bmp280_on_devkitc_times_out_and_prints_its_error() {
    let (_dir, block_dir) = block_project("devkitc-gy-bmp280");
    let scene_path = block_dir.join("scene.jsonc");
    let scene = fs::read_to_string(&scene_path)
        .unwrap()
        .lines()
        .filter(|line| !line.contains("3V3 to VCC"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&scene_path, scene).unwrap();

    let mut live = Live::new("t", Files::disk());
    run(&mut live, &block_dir, "open");
    run(
        &mut live,
        &block_dir,
        r#"step --until serial contains "SensorID was:" --timeout 200ms"#,
    );
    run(&mut live, &block_dir, "step 20ms");
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "BMP280 test""#,
    );
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "Could not find a valid BMP280 sensor, check wiring or try a different address!""#,
    );
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "SensorID was: 0x0""#,
    );
    let snap = live
        .run(&Command::parse("snapshot", &block_dir).unwrap().unwrap())
        .text();
    let errors: Vec<_> = snap
        .lines()
        .filter(|line| line.starts_with("error["))
        .collect();
    assert!(errors.is_empty(), "unexpected error diagnostics:\n{snap}");
}

/// A part holding SCL low longer than the configured I2C timeout (a closed switch from SCL to GND
/// beside a powered GY-BMP280) triggers `TIME_OUT`, fails `bmp.begin()` cleanly with the sketch's
/// error text, and leaves SCL idle high once released with no diagnostics.
#[test]
fn a_part_holding_scl_low_past_timeout_fails_bmp280_begin_without_faulting() {
    let (_dir, block_dir) = block_project("devkitc-gy-bmp280");
    let scene_path = block_dir.join("scene.jsonc");
    let scene = fs::read_to_string(&scene_path)
        .unwrap()
        .replacen(
            r#""mod": {"#,
            r#""sw": { "type": "tactile-switch-6mm" },
    "mod": {"#,
            1,
        )
        .replace(
            r#"["bb.j11", "bb.j27"], // GPIO8 (SDA) to SDA"#,
            r#"["bb.j11", "bb.j27"], // GPIO8 (SDA) to SDA
    ["bb.i28", "sw.a"],
    ["sw.b", "bb.i1"],"#,
        );
    fs::write(&scene_path, scene).unwrap();

    let mut live = Live::new("t", Files::disk());
    run(&mut live, &block_dir, "open");
    run(&mut live, &block_dir, "press @sw");
    run(&mut live, &block_dir, "step 50ms");
    run(&mut live, &block_dir, "release @sw");
    run(
        &mut live,
        &block_dir,
        r#"step --until serial contains "SensorID was:" --timeout 200ms"#,
    );
    run(&mut live, &block_dir, "step 20ms");
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "BMP280 test""#,
    );
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "Could not find a valid BMP280 sensor, check wiring or try a different address!""#,
    );
    run(
        &mut live,
        &block_dir,
        r#"expect serial contains "SensorID was: 0x0""#,
    );
    run(&mut live, &block_dir, "expect @board.GPIO9 high");
    run(&mut live, &block_dir, "expect no diagnostics");
}

/// Stock `Preferences` counter and typed keys write to NVS flash, read back across close/reopen,
/// and keep incrementing in flash across button presses.
#[test]
fn a_stock_preferences_sketch_writes_and_reads_keys_and_increments_on_press() {
    play(
        "esp32s3-stock-preferences",
        &[
            r#"step --until serial contains "prefs count=1 signed=-42 name=orbe raw=12345678 len=4" --timeout 1s"#,
            "press @btn1",
            r#"step --until serial contains "press count=2" --timeout 1s"#,
            "release @btn1",
            "step 30ms",
            "press @btn1",
            r#"step --until serial contains "press count=3" --timeout 1s"#,
            "release @btn1",
            "expect no diagnostics",
        ],
    );
}

/// Stock `EEPROM.begin/write/commit/read` persists bytes across `end()`/`begin()` and overwrites.
#[test]
fn a_stock_eeprom_sketch_commits_reads_and_overwrites_bytes() {
    play(
        "esp32s3-stock-eeprom",
        &[
            r#"step --until serial contains "eeprom ok=111 commit=11 first=a5,5a,11,22 second=3c,5a,11,22" --timeout 1s"#,
            "expect no diagnostics",
        ],
    );
}

/// Stock `nvs_flash_init` and `nvs_flash_erase` initialize NVS, erase all NVS sectors, confirm
/// erased keys are gone, and read back newly written values with no error.
#[test]
fn a_stock_nvs_sketch_initializes_erases_and_reads_back_keys() {
    play(
        "esp32s3-stock-nvs",
        &[
            r#"step --until serial contains "nvs ok=1 count=99 tag=after" --timeout 2s"#,
            "expect no diagnostics",
        ],
    );
}

/// Stock `LittleFS` formats blank flash, writes and appends a file, unmounts, remounts without
/// reformatting, and reads back the saved bytes.
#[test]
fn a_stock_littlefs_sketch_formats_writes_appends_remounts_and_reads_back() {
    play(
        "esp32s3-stock-littlefs",
        &[
            r#"step --until serial contains "littlefs mount=11 wrote=11 text=hello flash" --timeout 2s"#,
            "expect no diagnostics",
        ],
    );
}

/// Written flash survives the board's USB supply dropping to 0 V for 500 us and returning inside
/// a session, and a button-driven read-modify-write after it. The board's 3.3 V capacitors carry
/// the chip's draw through the dip, down to about 2.93 V, above its 2.44 V brown-out. A loss of
/// about 2 ms or more browns it out, and the run ends with `chip.power_on_restart` when the
/// supply returns, since the `esp32s3` model does not boot again.
#[test]
fn written_flash_survives_a_supply_dip_in_a_session() {
    let dir = project("esp32s3-stock-preferences");
    let netlist = orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc")).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    let parts = doc["parts"].as_array_mut().unwrap();
    let usb = parts
        .iter_mut()
        .find(|p| p["name"] == "usb__host")
        .expect("the devkitc's cable has a usb__host voltage source");
    usb["voltage"] = serde_json::json!({
        "kind": "steps",
        "initial": { "value": 5.0, "unit": "V" },
        "events": [
            { "t_ps": 60_000_000_000u64, "level": { "value": 0.0, "unit": "V" } },
            { "t_ps": 60_500_000_000u64, "level": { "value": 5.0, "unit": "V" } }
        ]
    });
    let btn = parts
        .iter_mut()
        .find(|p| {
            p["kind"] == "switch" && p["name"].as_str().is_some_and(|s| s.starts_with("btn1"))
        })
        .expect("scene has btn1 switch");
    btn["events"] = serde_json::json!([
        { "t_ps": 110_000_000_000u64, "state": "closed" },
        { "t_ps": 140_000_000_000u64, "state": "open" }
    ]);
    let json = serde_json::to_vec(&doc).unwrap();
    let mut session = orbe_engine::Session::open_json(&json, &netlist.blobs).unwrap();
    assert_eq!(
        session.advance_to(orbe_model::Time::from_ps(180_000_000_000)),
        orbe_engine::Status::Running
    );
    let bytes: Vec<u8> = session
        .serial_since(orbe_engine::SerialCursor::default())
        .map(|(slice, _)| slice.iter().map(|b| b.byte).collect())
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("prefs count=1 signed=-42 name=orbe raw=12345678 len=4"),
        "missing initial prefs write before supply dip: {text:?}"
    );
    assert!(
        text.contains("press count=2"),
        "missing incremented count after supply dip: {text:?}"
    );
    assert!(
        session.fault().is_none(),
        "unexpected fault: {:?}",
        session.fault()
    );
}

#[test]
fn a_stock_pcnt_sketch_counts_quadrature_filters_bounce_and_fires_limit_interrupts() {
    let (dir, mut live) = open("esp32s3-stock-pcnt");
    let path = dir.path();
    run(
        &mut live,
        path,
        r#"step --until serial contains "ready" --timeout 300ms"#,
    );
    // Forward quadrature cycle (+4).
    for line in [
        "press @enc_a",
        "step 2ms",
        "press @enc_b",
        "step 2ms",
        "release @enc_a",
        "step 2ms",
        "release @enc_b",
        "step 5ms",
        r#"expect serial contains "count 4""#,
    ] {
        run(&mut live, path, line);
    }
    // 2 us bounce is shorter than the 5 us glitch filter and must not advance the count.
    for line in ["press @enc_a", "step 2us", "release @enc_a", "step 5ms"] {
        run(&mut live, path, line);
    }
    let snap = live
        .run(&Command::parse("snapshot", path).unwrap().unwrap())
        .text();
    assert!(
        !snap.contains("count 5"),
        "short bounce was counted:\n{snap}"
    );
    // Second forward cycle hits high_limit (+8), resets to 0 and fires the watchpoint callback.
    for line in [
        "press @enc_a",
        "step 2ms",
        "press @enc_b",
        "step 2ms",
        "release @enc_a",
        "step 2ms",
        "release @enc_b",
        "step 5ms",
        r#"expect serial contains "limit 8""#,
    ] {
        run(&mut live, path, line);
    }
    // Reverse quadrature cycle (-4) and second reverse cycle to low_limit (-8).
    for line in [
        "press @enc_b",
        "step 2ms",
        "press @enc_a",
        "step 2ms",
        "release @enc_b",
        "step 2ms",
        "release @enc_a",
        "step 5ms",
        r#"expect serial contains "count -4""#,
        "press @enc_b",
        "step 2ms",
        "press @enc_a",
        "step 2ms",
        "release @enc_b",
        "step 2ms",
        "release @enc_a",
        "step 5ms",
        r#"expect serial contains "limit -8""#,
        "expect no diagnostics",
    ] {
        run(&mut live, path, line);
    }
}

#[test]
fn a_stock_temp_sketch_reads_ambient_and_default_temperature_across_ranges() {
    play(
        "esp32s3-stock-temp",
        &[
            r#"step --until serial contains "temp 25.0" --timeout 300ms"#,
            "set temperature 42",
            r#"step --until serial contains "temp 42.0" --timeout 200ms"#,
            "set temperature 95",
            r#"step --until serial contains "temp 95.0" --timeout 200ms"#,
            "set temperature -25",
            r#"step --until serial contains "temp -25.0" --timeout 200ms"#,
            "expect no diagnostics",
        ],
    );

    // Without a world block in scene.jsonc, ambient temperature defaults to 25 degC.
    let dir = project("esp32s3-stock-temp");
    let scene_path = dir.path().join("scene.jsonc");
    let no_world = fs::read_to_string(&scene_path)
        .unwrap()
        .replace(",\n  \"world\": { \"temperature\": 25 }", "");
    fs::write(&scene_path, no_world).unwrap();
    let mut live = Live::new("t", Files::disk());
    run(&mut live, dir.path(), "open");
    run(
        &mut live,
        dir.path(),
        r#"step --until serial contains "temp 25.0" --timeout 300ms"#,
    );
    run(&mut live, dir.path(), "expect no diagnostics");
}

/// Replaces the 5 V host source of the DevKitC-1's USB cable in a temporary test project with a
/// step waveform that drops 5 V to 0 V at `drop_ps` and restores it to 5 V at `restore_ps`.
fn schedule_devkit_usb_brownout(project_dir: &Path, drop_ps: u64, restore_ps: u64) {
    let usb_path = project_dir.join("parts/usb-cable-micro-b/parts/usb-host-5v/part.jsonc");
    let text = fs::read_to_string(&usb_path).unwrap();
    let needle = r#""voltage": { "value": 5.0, "unit": "V", "source": { "datasheet": { "doc": "USB 2.0 specification", "at": "VBUS nominal 5.0 V, the center of the high-power range 4.75 V to 5.25 V", "basis": "nominal" } } }"#;
    assert!(
        text.contains(needle),
        "unexpected usb-host-5v voltage field:\n{text}"
    );
    let replacement = format!(
        r#""voltage": {{ "kind": "steps", "initial": {{ "value": 5.0, "unit": "V", "source": {{ "closed_form": {{ "note": "test" }} }} }}, "events": [{{ "t_ps": {drop_ps}, "level": {{ "value": 0.0, "unit": "V", "source": {{ "closed_form": {{ "note": "test" }} }} }} }}, {{ "t_ps": {restore_ps}, "level": {{ "value": 5.0, "unit": "V", "source": {{ "closed_form": {{ "note": "test" }} }} }} }}] }}"#
    );
    fs::write(&usb_path, text.replace(needle, &replacement)).unwrap();
}

/// Dropping the DevKitC-1's 5 V rail to 0 V mid-run discharges 3V3 below 2.44 V: the LED turns
/// off and stays off across blink periods, driven/pulled GPIO pins release to unpowered, serial
/// stops, and restoring 5 V stops the run with `chip.power_on_restart`.
#[test]
fn devkitc_supply_drop_stops_led_serial_and_pins_and_return_faults() {
    // Part 1: stock blink sketch with external 100 kohm pull-downs on TX (UART0 TXD driven high)
    // and GPIO20 (USB D+ 2.4 kohm pull-up) so we can verify pins release to unpowered.
    let blink_dir = project("esp32s3-stock-blink");
    let blink_scene = blink_dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&blink_scene).unwrap();
    let text = text
        .replace(
            r#""led1": { "type": "led-5mm" }"#,
            r#""led1": { "type": "led-5mm" },
    "r_tx": { "type": "resistor-axial", "resistance": "100k" },
    "r_dp": { "type": "resistor-axial", "resistance": "100k" }"#,
        )
        .replace(
            r#"["led1.cathode", "board.GND"]"#,
            r#"["led1.cathode", "board.GND"],
    ["board.TX", "r_tx.a"],
    ["r_tx.b", "board.GND"],
    ["board.GPIO20", "r_dp.a"],
    ["r_dp.b", "board.GND"]"#,
        );
    fs::write(&blink_scene, text).unwrap();
    // Drop 5 V at 300 ms, restore at 1000 ms.
    schedule_devkit_usb_brownout(blink_dir.path(), 300_000_000_000, 1_000_000_000_000);

    let mut live = Live::new("t", Files::disk());
    run(&mut live, blink_dir.path(), "open");
    run(&mut live, blink_dir.path(), "step 250ms");
    run(&mut live, blink_dir.path(), "expect @led1 lit");
    run(
        &mut live,
        blink_dir.path(),
        r#"expect serial contains "ready""#,
    );
    run(&mut live, blink_dir.path(), "expect @board.GPIO4 high");
    run(&mut live, blink_dir.path(), "expect @board.TX high");
    run(&mut live, blink_dir.path(), "expect @board.GPIO20 high");

    // Step past the 300 ms drop: 3V3 discharges below 2.44 V within ~5 ms through the lit LED.
    // Every pin releases to Drive::Off (pad leakage only: TX and GPIO20 drop near 0 V into their
    // 100k pull-downs, and GPIO4 drops to diode-leakage voltage with sub-microamp LED current).
    run(&mut live, blink_dir.path(), "step 100ms");
    run(&mut live, blink_dir.path(), "expect @board.3V3 < 2.4V");
    run(&mut live, blink_dir.path(), "expect @led1 off");
    run(&mut live, blink_dir.path(), "expect @led1.i < 1uA");
    run(&mut live, blink_dir.path(), "expect @board.GPIO4 low");
    run(&mut live, blink_dir.path(), "expect @board.GPIO4 < 0.5V");
    run(&mut live, blink_dir.path(), "expect @board.TX low");
    run(&mut live, blink_dir.path(), "expect @board.TX < 0.05V");
    run(&mut live, blink_dir.path(), "expect @board.GPIO20 low");
    run(&mut live, blink_dir.path(), "expect @board.GPIO20 < 0.05V");

    // Step 600 ms while still unpowered (past a full 500 ms blink toggle): stays off and silent.
    run(&mut live, blink_dir.path(), "step 600ms");
    run(&mut live, blink_dir.path(), "expect @led1 off");
    run(&mut live, blink_dir.path(), "expect @led1.i < 1uA");
    run(&mut live, blink_dir.path(), "expect @board.GPIO4 low");
    run(&mut live, blink_dir.path(), "expect @board.GPIO4 < 0.5V");
    run(&mut live, blink_dir.path(), "expect @board.TX low");
    run(&mut live, blink_dir.path(), "expect @board.TX < 0.05V");
    run(&mut live, blink_dir.path(), "expect @board.GPIO20 low");
    run(&mut live, blink_dir.path(), "expect @board.GPIO20 < 0.05V");

    // Step past 1000 ms where 5 V returns: run must fault with chip.power_on_restart.
    let step = Command::parse("step 100ms", blink_dir.path())
        .unwrap()
        .unwrap();
    let reply = live.run(&step);
    assert!(
        !reply.ok(),
        "restoring 5 V after power loss must stop with chip.power_on_restart: {}",
        reply.text()
    );
    assert!(
        reply.text().contains("chip.power_on_restart"),
        "expected chip.power_on_restart, got:\n{}",
        reply.text()
    );
    let snap = live
        .run(
            &Command::parse("snapshot", blink_dir.path())
                .unwrap()
                .unwrap(),
        )
        .text();
    assert!(
        snap.contains("error[chip.power_on_restart]")
            && snap.contains("power-on restart of the ESP32-S3 is not simulated yet"),
        "snapshot missing power-on restart error:\n{snap}"
    );

    // Part 2: stock serial counter sketch (prints "tick" every 100 ms).
    let serial_dir = project("esp32s3-stock-serial");
    // Drop 5 V at 350 ms, restore at 950 ms.
    schedule_devkit_usb_brownout(serial_dir.path(), 350_000_000_000, 950_000_000_000);
    let mut live = Live::new("t", Files::disk());
    run(&mut live, serial_dir.path(), "open");
    run(&mut live, serial_dir.path(), "step 300ms");
    run(
        &mut live,
        serial_dir.path(),
        r#"expect serial contains "ready""#,
    );
    run(
        &mut live,
        serial_dir.path(),
        r#"expect serial contains "tick""#,
    );

    // Step to 480 ms (130 ms after 5 V drops; 3V3 decays below 2.44 V via the onboard RGB LED idle
    // draw within ~45 ms).
    run(&mut live, serial_dir.path(), "step 180ms");
    run(&mut live, serial_dir.path(), "expect @board.3V3 < 2.4V");
    let Data::Snapshot(before) = run(&mut live, serial_dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    let ticks_before = printed(&before).matches("tick").count();
    assert!(ticks_before >= 2, "serial so far: {:?}", before.serial);

    // Step another 400 ms (4 full tick periods) while unpowered: zero new serial output.
    run(&mut live, serial_dir.path(), "step 400ms");
    let Data::Snapshot(after) = run(&mut live, serial_dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    assert_eq!(
        after.serial, before.serial,
        "serial must stop while unpowered"
    );

    // Step past 950 ms where 5 V returns: faults with chip.power_on_restart.
    let step = Command::parse("step 100ms", serial_dir.path())
        .unwrap()
        .unwrap();
    let reply = live.run(&step);
    assert!(
        !reply.ok() && reply.text().contains("chip.power_on_restart"),
        "expected chip.power_on_restart on power return, got:\n{}",
        reply.text()
    );
}

/// Stepping `3V3` to the exact 2.44 V brown-out level and holding it there stops the ESP32-S3
/// without raising `chip.power_on_restart`; opening an external 5 V feed lets `3V3` discharge
/// monotonically through 2.44 V toward 0 V without a spurious restart; re-applying 5 V after the
/// brown-out raises `chip.power_on_restart` as `3V3` rises back into the 3.0 V operating range.
#[test]
fn devkitc_exact_brownout_and_monotonic_fall_do_not_false_restart() {
    // Part 1: 3V3 steps from 3.3 V to exact 2.44 V at 200 ms and stays there through 600 ms.
    let sag_dir = project("esp32s3-stock-blink");
    fs::create_dir_all(sag_dir.path().join("v3")).unwrap();
    fs::write(
        sag_dir.path().join("v3/part.jsonc"),
        r#"{
  "format": 1,
  "part": "v3",
  "license": "MIT OR Apache-2.0",
  "title": "v3",
  "pins": { "plus": [1], "minus": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": {
      "kind": "steps",
      "initial": { "value": 3.3, "unit": "V", "source": { "closed_form": { "note": "test" } } },
      "events": [
        { "t_ps": 200000000000, "level": { "value": 2.44, "unit": "V", "source": { "closed_form": { "note": "test" } } } }
      ]
    },
    "pins": { "p": "plus", "n": "minus" }
  }
}
"#,
    )
    .unwrap();
    fs::write(
        sag_dir.path().join("scene.jsonc"),
        r#"{
  "format": 1,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
    "v3": { "type": "./v3" },
    "r5": { "type": "resistor-axial", "resistance": "1M" }
  },
  "wires": [
    ["board.GPIO4", "r1.a"],
    ["r1.b", "led1.anode"],
    ["led1.cathode", "board.GND"],
    ["v3.plus", "board.3V3"],
    ["v3.minus", "board.GND"],
    ["board.5V", "r5.a"],
    ["r5.b", "board.GND"]
  ],
  "ground": "board.GND"
}
"#,
    )
    .unwrap();

    let mut live = Live::new("t", Files::disk());
    run(&mut live, sag_dir.path(), "open");
    run(&mut live, sag_dir.path(), "step 200ms");
    run(
        &mut live,
        sag_dir.path(),
        r#"expect serial contains "ready""#,
    );
    let Data::Snapshot(at_drop) = run(&mut live, sag_dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    run(&mut live, sag_dir.path(), "step 5ns");
    run(&mut live, sag_dir.path(), "step 400ms");
    run(&mut live, sag_dir.path(), "expect @led1 off");
    run(&mut live, sag_dir.path(), "expect @board.GPIO4 low");
    let Data::Snapshot(after_sag) = run(&mut live, sag_dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    assert_eq!(
        after_sag.serial, at_drop.serial,
        "chip must stay silent while held at 2.44 V"
    );
    let sag_snap_text = live
        .run(&Command::parse("snapshot", sag_dir.path()).unwrap().unwrap())
        .text();
    assert!(
        !sag_snap_text.contains("chip.power_on_restart"),
        "holding 3V3 at 2.44 V must not raise chip.power_on_restart:\n{sag_snap_text}"
    );

    // Part 2: external 5 V feed switched onto board.5V, opened to let 3V3 fall monotonically
    // through 2.44 V to near 0 V, then closed again to confirm restart fault on power return.
    let ext_dir = project("esp32s3-stock-blink");
    fs::create_dir_all(ext_dir.path().join("vext")).unwrap();
    fs::write(
        ext_dir.path().join("vext/part.jsonc"),
        r#"{
  "format": 1,
  "part": "vext",
  "license": "MIT OR Apache-2.0",
  "title": "vext",
  "pins": { "plus": [1], "minus": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": { "value": 5.0, "unit": "V", "source": { "closed_form": { "note": "test" } } },
    "pins": { "p": "plus", "n": "minus" }
  }
}
"#,
    )
    .unwrap();
    fs::write(
        ext_dir.path().join("scene.jsonc"),
        r#"{
  "format": 1,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
    "vext": { "type": "./vext" },
    "sw": { "type": "tactile-switch-6mm" }
  },
  "wires": [
    ["board.GPIO4", "r1.a"],
    ["r1.b", "led1.anode"],
    ["led1.cathode", "board.GND"],
    ["vext.plus", "sw.a"],
    ["sw.b", "board.5V"],
    ["vext.minus", "board.GND"]
  ],
  "ground": "board.GND"
}
"#,
    )
    .unwrap();

    let mut live = Live::new("t", Files::disk());
    run(&mut live, ext_dir.path(), "open");
    run(&mut live, ext_dir.path(), "step 30ms");
    run(&mut live, ext_dir.path(), "expect @board.5V < 0.01V");
    run(&mut live, ext_dir.path(), "expect @board.3V3 < 1.2V");
    run(&mut live, ext_dir.path(), "expect @led1 off");

    // Power on once: boots cleanly with no error.
    run(&mut live, ext_dir.path(), "press @sw");
    run(
        &mut live,
        ext_dir.path(),
        r#"step --until serial contains "ready" --timeout 80ms"#,
    );
    run(&mut live, ext_dir.path(), "step 20ms");
    run(&mut live, ext_dir.path(), "expect @board.3V3 > 3.2V");
    run(&mut live, ext_dir.path(), "expect @board.GPIO4 high");
    run(&mut live, ext_dir.path(), "expect @led1 lit");

    // Open the 5 V feed: 3V3 falls monotonically past 2.44 V to its unpowered floor with no
    // restart error.
    run(&mut live, ext_dir.path(), "release @sw");
    run(&mut live, ext_dir.path(), "step 500ms");
    run(&mut live, ext_dir.path(), "expect @board.5V < 0.01V");
    run(&mut live, ext_dir.path(), "expect @board.3V3 < 1.2V");
    run(&mut live, ext_dir.path(), "expect @led1 off");
    run(&mut live, ext_dir.path(), "expect @board.GPIO4 low");

    // Re-close the 5 V feed: 3V3 rises back to 3.3 V and raises chip.power_on_restart on the way up.
    run(&mut live, ext_dir.path(), "press @sw");
    let step = Command::parse("step 20ms", ext_dir.path())
        .unwrap()
        .unwrap();
    let reply = live.run(&step);
    assert!(
        !reply.ok() && reply.text().contains("chip.power_on_restart"),
        "re-applying 5 V after brown-out must fault with chip.power_on_restart, got:\n{}",
        reply.text()
    );
}

/// Stepping an ideal `3V3` rail on the DevKitC-1 from 0 V to exactly 3.0 V (which is both the
/// ESP32-S3's Table 5-2 minimum and the onboard SK68XXMINI-HS RGB LED's 3.0 V `min_supply`)
/// completes promptly, boots into `"ready"`, keeps ticking, and raises no `chip.power_on_restart`.
#[test]
fn devkitc_cold_start_step_to_exact_3v_boots_and_ticks() {
    let dir = project("esp32s3-stock-serial");
    // No USB cable, so the ideal `v3` source alone drives 3V3.
    fs::create_dir_all(dir.path().join("v3")).unwrap();
    fs::write(
        dir.path().join("v3/part.jsonc"),
        r#"{
  "format": 1,
  "part": "v3",
  "license": "MIT OR Apache-2.0",
  "title": "v3",
  "pins": { "plus": [1], "minus": [2] },
  "model": {
    "kind": "voltage_source",
    "voltage": {
      "kind": "steps",
      "initial": { "value": 0.0, "unit": "V", "source": { "closed_form": { "note": "test" } } },
      "events": [
        { "t_ps": 80000000000, "level": { "value": 3.0, "unit": "V", "source": { "closed_form": { "note": "test" } } } }
      ]
    },
    "pins": { "p": "plus", "n": "minus" }
  }
}
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 1,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "v3": { "type": "./v3" }
  },
  "wires": [
    ["v3.plus", "board.3V3"],
    ["v3.minus", "board.GND"]
  ],
  "ground": "board.GND"
}
"#,
    )
    .unwrap();

    let mut live = Live::new("t", Files::disk());
    run(&mut live, dir.path(), "open");
    run(&mut live, dir.path(), "step 80ms");
    let Data::Snapshot(before) = run(&mut live, dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    assert!(
        before.serial.is_empty(),
        "chip must stay silent while 3V3 is 0 V: {:?}",
        before.serial
    );

    // Cross the 80 ms 0 V -> 3.0 V edge and step 1 ms past it; must complete without chattering.
    run(&mut live, dir.path(), "step 1000ps");
    run(&mut live, dir.path(), "step 1ms");
    run(
        &mut live,
        dir.path(),
        r#"step --until serial contains "ready" --timeout 150ms"#,
    );
    run(&mut live, dir.path(), "step 250ms");
    let Data::Snapshot(after) = run(&mut live, dir.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    assert!(
        printed(&after).contains("ready"),
        "expected ready banner, got: {:?}",
        after.serial
    );
    assert!(
        printed(&after).matches("tick").count() >= 2,
        "expected chip to keep ticking after ready, got: {:?}",
        after.serial
    );
    let snap_text = live
        .run(&Command::parse("snapshot", dir.path()).unwrap().unwrap())
        .text();
    assert!(
        !snap_text.contains("chip.power_on_restart"),
        "cold start to 3.0 V must not raise chip.power_on_restart:\n{snap_text}"
    );
}

#[test]
fn a_stock_crypto_sketch_verifies_sha_aes_and_rsa_vectors() {
    play(
        "esp32s3-stock-crypto",
        &[
            r#"step --until serial contains "all crypto ok" --timeout 500ms"#,
            r#"expect serial contains "sha1 ok""#,
            r#"expect serial contains "sha256 ok""#,
            r#"expect serial contains "sha384 ok""#,
            r#"expect serial contains "sha512 ok""#,
            r#"expect serial contains "sha512_dma ok""#,
            r#"expect serial contains "aes128_ecb ok""#,
            r#"expect serial contains "aes256_ecb ok""#,
            r#"expect serial contains "aes128_cbc ok""#,
            r#"expect serial contains "aes256_cbc ok""#,
            r#"expect serial contains "aes256_cbc_irq ok""#,
            r#"expect serial contains "aes128_ctr ok""#,
            r#"expect serial contains "aes256_ctr ok""#,
            r#"expect serial contains "aes128_gcm ok""#,
            r#"expect serial contains "rsa2048_pk ok""#,
            "expect no diagnostics",
        ],
    );
}

/// Stock Arduino sketch using `Wire` (I2C0 on GPIO8/9) to read a `gy-bmp280` and `Wire1` (I2C1
/// on GPIO17/18) to drive an `oled-ssd1306-128x64` with `Adafruit_SSD1306`, displaying the BMP280
/// chip ID on the OLED with no diagnostics.
#[test]
fn a_stock_wire_and_wire1_sketch_reads_bmp280_and_draws_on_oled() {
    play(
        "esp32s3-stock-wire1",
        &[
            r#"step --until serial contains "drawn" --timeout 1s"#,
            r#"expect serial contains "bmp id 58 err 0 raw 411180 519616""#,
            "expect @oled.display.screen shows oled.screen",
            "expect no diagnostics",
        ],
    );
}

/// Stock Arduino sketch using `SPI` (FSPI / SPI2 on GPIO10-13) and `SPIClass hspi(HSPI)` (SPI3 on
/// GPIO4-7) with hardware CS finishes both transfers and leaves both CS pins idle high with no
/// diagnostics.
#[test]
fn a_stock_fspi_and_hspi_sketch_runs_both_buses_with_no_diagnostics() {
    play(
        "esp32s3-stock-hspi",
        &[
            r#"step --until serial contains "ready" --timeout 300ms"#,
            r#"expect serial contains "fspi ff ff ff hspi ff ff ff""#,
            "expect @board.GPIO10 high",
            "expect @board.GPIO7 high",
            "expect no diagnostics",
        ],
    );
}

/// Wiring `SPIClass(HSPI)` (SPI3) into an `hc595-dip16` faults with `chip.link_unsupported`
/// naming `SPI3`, matching SPI2's refusal.
#[test]
fn a_stock_hspi_into_hc595_stops_with_link_unsupported() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
        "usb": { "type": "usb-cable-micro-b" },
        "sr": { "type": "hc595-dip16" }
      },
      "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j2" } },
      "wires": [
        ["board.3V3", "sr.VCC"],
        ["board.3V3", "sr.SRCLR"],
        ["board.GND", "sr.GND"],
        ["board.GND", "sr.OE"],
        ["board.GPIO6", "sr.SER"],
        ["board.GPIO4", "sr.SRCLK"],
        ["board.GPIO7", "sr.RCLK"]
      ],
      "ground": "board.GND"
    }"#;
    let (step_text, snap_text) = expect_link_unsupported("esp32s3-stock-hspi", scene);
    assert!(!snap_text.contains("ready"), "{snap_text}");
    for text in [&step_text, &snap_text] {
        assert!(text.contains("SPI3"), "{text}");
        assert!(
            text.contains("board.GPIO4")
                || text.contains("board.GPIO6")
                || text.contains("board.GPIO7"),
            "{text}"
        );
        assert!(
            text.contains("runs hardware SPI only into parts that take SPI directly"),
            "{text}"
        );
    }
}

/// Stock Arduino sketch calling `esp_light_sleep_start()` across three timer intervals (50 ms,
/// 150 ms, 300 ms) holds GPIO4/GPIO5 outputs across each sleep interval, reports timer wakeup
/// cause and elapsed `esp_timer_get_time()` delta, and prints clean Serial output after wake.
#[test]
fn a_stock_light_sleep_sketch_wakes_on_timer_holds_gpio_and_prints_serial() {
    let (project, mut live) = open("esp32s3-stock-lightsleep");
    // Step into the middle of the first 50 ms light sleep and confirm GPIO4/GPIO5 are held.
    run(&mut live, project.path(), "step 35ms");
    run(&mut live, project.path(), "expect @board.GPIO4 high");
    run(&mut live, project.path(), "expect @board.GPIO5 low");
    // Step into the middle of the second 150 ms light sleep and confirm toggled outputs are held.
    run(&mut live, project.path(), "step 100ms");
    run(&mut live, project.path(), "expect @board.GPIO4 low");
    run(&mut live, project.path(), "expect @board.GPIO5 high");
    // Finish the third 300 ms sleep and verify Serial output, wakeup cause, intervals and clean run.
    run(
        &mut live,
        project.path(),
        r#"step --until serial contains "timer ok" --timeout 1s"#,
    );
    run(&mut live, project.path(), "expect @board.GPIO4 high");
    run(&mut live, project.path(), "expect @board.GPIO5 high");
    run(&mut live, project.path(), "expect no diagnostics");

    let Data::Snapshot(snap) = run(&mut live, project.path(), "snapshot") else {
        panic!("expected snapshot");
    };
    // ESP-IDF initializes `sleep_time_overhead_out` to `DEFAULT_SLEEP_OUT_OVERHEAD_US` (8628 us
    // on ESP32-S3 with `!CONFIG_PM_SLP_IRAM_OPT`) on the first sleep, then calibrates it from the
    // measured wakeup CCOUNT on subsequent sleeps (`sleep_modes.c:186-189,1614-1616`).
    let expected = [
        (0usize, 40_000i64..=45_000, 1, 0),
        (1usize, 149_000i64..=151_000, 0, 1),
        (2usize, 299_000i64..=301_000, 1, 1),
    ];
    for (idx, range, g4, g5) in expected {
        let prefix = format!("wake {idx} cause=4 dt=");
        let sent = printed(&snap);
        let line = sent
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing `{prefix}` in:\n{sent}"));
        let suffix = format!(" g4={g4} g5={g5}");
        assert!(line.ends_with(&suffix), "unexpected wake line: {line}");
        let dt_str = line
            .strip_prefix(&prefix)
            .unwrap()
            .strip_suffix(&suffix)
            .unwrap();
        let dt_us: i64 = dt_str.parse().unwrap();
        assert!(
            range.contains(&dt_us),
            "wake {idx} dt={dt_us} us outside {range:?}"
        );
    }
}

/// Pressing `@board.sw_reset` on the DevKitC-1 holds the ESP32-S3 in reset while pressed,
/// follows the schematic's R5 (10 kOhm) / C6 (1 uF) EN RC delay after release, and restarts the
/// firmware cleanly so `setup()` runs again, serial prints the boot banner again, and outputs
/// return to their boot state.
#[test]
fn devkitc_sw_reset_restarts_firmware_holds_in_reset_and_follows_en_rc_delay() {
    let dir = tempfile::tempdir().unwrap();
    let root = repo();
    copy_dir(&root.join("blocks/devkitc-button-led"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    let catalog = root.join("parts");
    let mut ids: Vec<String> = fs::read_dir(&catalog)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| catalog.join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();
    for id in &ids {
        let dest = dir.path().join("parts").join(id);
        copy_dir(&catalog.join(id), &dest);
        layout::nest_uses(&catalog, &dest, &mut Vec::new());
    }
    let path = dir.path();
    let mut live = Live::new("t", Files::disk());
    let Data::Opened { diagnostics, .. } = run(&mut live, path, "open") else {
        panic!("open opened nothing");
    };
    assert!(
        diagnostics.iter().all(|d| d.accepted().is_some()),
        "{diagnostics:?}"
    );

    // Initial boot: setup() drives the onboard RGB LED red and prints "red".
    run(&mut live, path, "step 400ms");
    run(&mut live, path, "expect @board.led rgb(40,0,0)");
    let Data::Snapshot(before_press) = run(&mut live, path, "snapshot") else {
        panic!("expected snapshot");
    };
    assert_eq!(
        printed(&before_press).matches("red").count(),
        1,
        "expected one boot banner before reset: {:?}",
        before_press.serial
    );

    // Press @btn1 to cycle the RGB LED to green.
    run(&mut live, path, "press @btn1");
    run(&mut live, path, "step 80ms");
    run(&mut live, path, "expect @board.led rgb(0,40,0)");
    run(&mut live, path, r#"expect serial contains "green""#);
    run(&mut live, path, "release @btn1");
    run(&mut live, path, "step 30ms");

    // Press and hold @board.sw_reset: RST drops near 0 V and the chip stays held in reset, so
    // pressing @btn1 while reset is held produces no LED change and no serial output.
    run(&mut live, path, "press @board.sw_reset");
    run(&mut live, path, "step 20ms");
    let Data::Got(rst_held) = run(&mut live, path, "get @board.RST") else {
        panic!("expected got for @board.RST");
    };
    let orbe_session::Reading::Pin { v: rst_held_v, .. } = rst_held.value else {
        panic!(
            "expected Pin reading for @board.RST, got {:?}",
            rst_held.value
        );
    };
    assert!(
        rst_held_v < 0.05,
        "expected board.RST near 0 V while sw_reset is held, got {rst_held_v} V",
    );
    run(&mut live, path, "press @btn1");
    run(&mut live, path, "step 80ms");
    run(&mut live, path, "release @btn1");
    run(&mut live, path, "step 20ms");
    let Data::Snapshot(while_held) = run(&mut live, path, "snapshot") else {
        panic!("expected snapshot");
    };
    assert!(
        !printed(&while_held).contains("blue"),
        "chip kept executing while sw_reset was held: {:?}",
        while_held.serial
    );
    assert_eq!(
        printed(&while_held).matches("red").count(),
        1,
        "chip restarted before sw_reset was released: {:?}",
        while_held.serial
    );

    // Release @board.sw_reset: C6 (1 uF) charges through R5 (10 kOhm, tau = 10 ms), so 5 ms
    // after release board.RST is still below VIH (0.75 * 3.3 V = 2.475 V) and the chip is still
    // in reset.
    run(&mut live, path, "release @board.sw_reset");
    run(&mut live, path, "step 5ms");
    let Data::Got(rst_rc) = run(&mut live, path, "get @board.RST") else {
        panic!("expected got for @board.RST");
    };
    let orbe_session::Reading::Pin { v: rst_rc_v, .. } = rst_rc.value else {
        panic!(
            "expected Pin reading for @board.RST, got {:?}",
            rst_rc.value
        );
    };
    assert!(
        (0.8..2.3).contains(&rst_rc_v),
        "expected board.RST on R5*C6 (10 ms) RC ramp at +5 ms (~1.3 V), got {rst_rc_v} V",
    );

    // Once RST crosses 0.75 * VDD (~13.86 ms after release), the chip restarts: setup() runs
    // again, prints "red" a second time, and returns @board.led to rgb(40,0,0).
    run(&mut live, path, "step 400ms");
    let Data::Got(rst_high) = run(&mut live, path, "get @board.RST") else {
        panic!("expected got for @board.RST");
    };
    let orbe_session::Reading::Pin { v: rst_high_v, .. } = rst_high.value else {
        panic!(
            "expected Pin reading for @board.RST, got {:?}",
            rst_high.value
        );
    };
    assert!(
        rst_high_v > 3.2,
        "expected board.RST near 3.3 V after RC charge, got {rst_high_v} V",
    );
    run(&mut live, path, "expect @board.led rgb(40,0,0)");
    let Data::Snapshot(after_reset) = run(&mut live, path, "snapshot") else {
        panic!("expected snapshot");
    };
    assert_eq!(
        printed(&after_reset).matches("red").count(),
        2,
        "expected setup() to print boot banner a second time after sw_reset: {:?}",
        after_reset.serial
    );
    assert!(
        !printed(&after_reset).contains("blue"),
        "unexpected 'blue' in serial: {:?}",
        after_reset.serial
    );

    // After restart, @btn1 cycles the LED to green again.
    run(&mut live, path, "press @btn1");
    run(&mut live, path, "step 80ms");
    run(&mut live, path, "expect @board.led rgb(0,40,0)");
    let Data::Snapshot(after_btn) = run(&mut live, path, "snapshot") else {
        panic!("expected snapshot");
    };
    assert_eq!(
        printed(&after_btn).matches("green").count(),
        2,
        "expected second green press after restart: {:?}",
        after_btn.serial
    );
    run(&mut live, path, "expect no diagnostics");
}

/// Pressing `@board.sw_reset` on the DevKitC-1 sets `RTC_CNTL_RESET_STATE_REG` to `POWERON_RESET`
/// (`0x01`, ESP32-S3 TRM v1.8 Section 7.1.4, Table 7.1-1), so ESP-IDF firmware calling
/// `esp_reset_reason()` after a reset button press reads `ESP_RST_POWERON` (`1`). The app's
/// console is USB Serial/JTAG, so its cable is in J4, and the host stays across the reset.
#[test]
fn devkitc_sw_reset_reports_esp_rst_poweron_reset_reason() {
    let dir = tempfile::tempdir().unwrap();
    let root = repo();
    let blobs_dir = root.join("packages/engine/tests/circuits/esp32s3-screen/blobs");
    fs::copy(
        blobs_dir.join("978d83c84af3a8b59ecf9763499ac8c18f4d4231f9499bbe4b2acd99863325be"),
        dir.path().join("partitions.bin"),
    )
    .unwrap();
    fs::copy(
        blobs_dir.join("4834e192fe3740181c7ded0caa65a3f7d5b180553f7b1bd37e41156c0a030fdd"),
        dir.path().join("app.bin"),
    )
    .unwrap();
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },
    "usb": { "type": "usb-cable-micro-b" }
  },
  "layout": { "board": { "at": [0, 0, 0] }, "usb": { "mate": "board.j4" } },
  "wires": [],
  "ground": "board.GND"
}
"#,
    )
    .unwrap();
    let catalog = root.join("parts");
    let mut ids: Vec<String> = fs::read_dir(&catalog)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| catalog.join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();
    for id in &ids {
        let dest = dir.path().join("parts").join(id);
        copy_dir(&catalog.join(id), &dest);
        layout::nest_uses(&catalog, &dest, &mut Vec::new());
    }
    let netlist = orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc")).unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    let parts = doc["parts"].as_array_mut().unwrap();
    let mcu = parts
        .iter_mut()
        .find(|p| p["kind"] == "esp32s3")
        .expect("devkitc has esp32s3 MCU");
    // Send 'g' (103) to wake `knob_console_wait_go()` once before reset and once after reset.
    mcu["console"] = serde_json::json!([
        { "t_ps": 100_000_000_000u64, "bytes": [103] },
        { "t_ps": 450_000_000_000u64, "bytes": [103] }
    ]);
    let sw_reset = parts
        .iter_mut()
        .find(|p| p["name"] == "board__sw_reset")
        .expect("devkitc has board__sw_reset");
    sw_reset["events"] = serde_json::json!([
        { "t_ps": 200_000_000_000u64, "state": "closed" },
        { "t_ps": 230_000_000_000u64, "state": "open" }
    ]);
    let json = serde_json::to_vec(&doc).unwrap();
    let mut session = orbe_engine::Session::open_json(&json, &netlist.blobs).unwrap();
    assert_eq!(
        session.advance_to(orbe_model::Time::from_ps(600_000_000_000)),
        orbe_engine::Status::Running
    );
    assert!(
        session.fault().is_none(),
        "unexpected fault: {:?}",
        session.fault()
    );
    let bytes: Vec<u8> = session
        .serial_since(orbe_engine::SerialCursor::default())
        .map(|(slice, _)| slice.iter().map(|b| b.byte).collect())
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(
        text.matches("LCD CAPTURE START").count(),
        2,
        "expected boot banner twice (before and after sw_reset): {text:?}"
    );
    assert!(
        text.contains("LCD INFO reset_reason 1"),
        "expected ESP_RST_POWERON (1) after sw_reset, got: {text:?}"
    );
    // Only the board's accepted LED supply warning may appear; no chip/unmodeled warnings.
    for diag in session.diagnostics() {
        let s = serde_json::to_string(&diag).unwrap();
        assert!(
            s.contains("board__led") && s.contains("rating.supply_low"),
            "unexpected diagnostic after sw_reset: {s}"
        );
    }
}

/// Written NVS flash contents survive a `@board.sw_reset` chip reset on the DevKitC-1.
#[test]
fn devkitc_sw_reset_preserves_nvs_flash_across_reset() {
    play(
        "esp32s3-stock-preferences",
        &[
            r#"step --until serial contains "prefs count=1 signed=-42 name=orbe raw=12345678 len=4" --timeout 1s"#,
            "press @btn1",
            r#"step --until serial contains "press count=2" --timeout 1s"#,
            "release @btn1",
            "step 20ms",
            "press @board.sw_reset",
            "step 20ms",
            "release @board.sw_reset",
            r#"step --until serial contains "prefs count=3 signed=-42 name=orbe raw=12345678 len=4" --timeout 1s"#,
            "expect no diagnostics",
        ],
    );
}

/// Holding `@board.sw_boot` while `@board.sw_reset` releases straps GPIO0 low, which selects the
/// ROM's download boot (ESP32-S3 Series Datasheet v2.2 Table 3-3). The model runs only the app in
/// flash, so the run ends with `chip.unsupported_setting` instead of booting the app.
#[test]
fn devkitc_reset_with_boot_held_refuses_download_boot() {
    let (project, mut live) = open("esp32s3-stock-preferences");
    let path = project.path();
    for line in [
        r#"step --until serial contains "prefs count=1" --timeout 1s"#,
        "press @board.sw_boot",
        "press @board.sw_reset",
        "step 20ms",
        "release @board.sw_reset",
    ] {
        run(&mut live, path, line);
    }
    let step = live.run(&Command::parse("step 50ms", path).unwrap().unwrap());
    let text = step.text();
    assert!(!step.ok(), "the step should fault:\n{text}");
    assert!(
        text.contains("error[chip.unsupported_setting]")
            && text
                .contains("came out of CHIP_PU reset with GPIO0 low, the strap for download boot"),
        "expected the download-boot refusal:\n{text}"
    );
}

/// A sketch that crashes a different way on each start prints ESP-IDF's panic text and starts
/// again, with `ESP_RST_PANIC` as its reset reason, 4. Each way it crashed is one `chip.crashed`,
/// a build problem that counts its times, and its restart of its own is none, with `ESP_RST_SW`,
/// 3. A run split at other times is the same run.
#[test]
fn a_stock_sketch_that_crashes_prints_its_panic_and_starts_again() {
    let crashed = |steps: &[&str]| {
        let (project, mut live) = open("esp32s3-stock-crash");
        for step in steps {
            run(&mut live, project.path(), step);
        }
        let sent: String = live.serial().iter().map(|port| port.text).collect();
        let Data::Snapshot(snapshot) = run(&mut live, project.path(), "snapshot") else {
            panic!("no snapshot");
        };
        let found: Vec<String> = (snapshot.diagnostics.iter())
            .filter(|diagnostic| diagnostic.accepted().is_none())
            .map(|diagnostic| {
                let data = &diagnostic.json["data"];
                assert_eq!(diagnostic.group(), Some(Group::BuildProblem));
                let (kind, times) = (data["kind"].as_str().unwrap(), &data["times"]);
                format!("{} {kind} {times}", diagnostic.code)
            })
            .collect();
        let counts = orbe_session::verdict::counts(&snapshot.diagnostics);
        assert_eq!(counts, "4 problems, 1 accepted");
        run(
            &mut live,
            project.path(),
            "expect warning chip.crashed @board",
        );
        (sent, found)
    };
    let (sent, found) = crashed(&["step 2270ms"]);
    assert_eq!(
        found,
        [
            "chip.crashed LoadProhibited 1",
            "chip.crashed IntegerDivideByZero 1",
            "chip.crashed IllegalInstruction 2",
            "chip.crashed StackCanary 1",
        ]
    );
    let mut rest = sent.as_str();
    for text in [
        "start 1, reason 3\n",
        "Guru Meditation Error: Core  1 panic'ed (LoadProhibited). Exception was unhandled.\r\n",
        "EXCVADDR: 0x00000000",
        "Backtrace: 0x",
        "Rebooting...\r\nstart 2, reason 4\n",
        "Guru Meditation Error: Core  1 panic'ed (IntegerDivideByZero). Exception was unhandled.\r\n",
        "Rebooting...\r\nstart 3, reason 4\n",
        "abort() was called at PC 0x",
        "Rebooting...\r\nstart 4, reason 4\n",
        "Stack canary watchpoint triggered (small)",
        "Rebooting...\r\nstart 5, reason 4\nstart 6, reason 3\n",
        "CORRUPT HEAP: Bad tail at 0x",
        "assert failed: multi_heap_free",
        "Rebooting...\r\nstart 7, reason 4\nup\r\n",
    ] {
        let at = rest
            .find(text)
            .unwrap_or_else(|| panic!("no `{text}` in:\n{rest}"));
        rest = &rest[at + text.len()..];
    }
    assert_eq!(rest, "", "it stays up");
    let split = [
        "step 10.3ms",
        "step 1us",
        "step 437ms",
        "step 1s",
        "step 822.699ms",
    ];
    assert_eq!(crashed(&split), (sent, found));
}

/// What every serial port of `snapshot` shows, one after another.
fn printed(snapshot: &Snapshot) -> String {
    snapshot
        .serial
        .iter()
        .map(|port| port.text.as_str())
        .collect()
}
