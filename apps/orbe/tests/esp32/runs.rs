//! The classic ESP32 with catalog parts, each scene a stock sketch and the values a person would
//! measure on it, and the mistakes orbe says with their part and their number.

use orbe_session::{Command, Data, Files, Live, Met};
use tempfile::TempDir;

use super::{board, on_a_switch};

const MS: u64 = 1_000_000_000;
const US: u64 = 1_000_000;

/// One session on a scene.
struct Session {
    live: Live,
    dir: TempDir,
    /// The simulated time it has reached, in ps.
    at: u64,
}

impl Session {
    fn open(dir: TempDir) -> Session {
        let live = Live::new("t", Files::disk());
        let mut session = Session { live, dir, at: 0 };
        session.run("open");
        session
    }

    fn run(&mut self, line: &str) -> Data {
        let command = Command::parse(line, self.dir.path()).unwrap().unwrap();
        let reply = self.live.run(&command);
        assert!(reply.ok(), "{line}: {}\n{}", reply.text(), self.serial());
        reply.data
    }

    fn all(&mut self, lines: &[&str]) {
        for line in lines {
            self.run(line);
        }
    }

    /// What the chip has sent.
    fn serial(&self) -> String {
        self.live.serial().iter().map(|port| port.text).collect()
    }

    /// What `line` prints.
    fn text(&mut self, line: &str) -> String {
        let command = Command::parse(line, self.dir.path()).unwrap().unwrap();
        self.live.run(&command).text()
    }

    /// The picosecond `pin` is at `level`, now or at its next edge.
    fn edge(&mut self, pin: &str, level: &str) -> u64 {
        let line = format!("step --until @mcu.{pin} {level} --timeout 50ms");
        let Data::Stepped(stepped) = self.run(&line) else {
            panic!("{line} did not step");
        };
        match stepped.met {
            Some(Met::Edge(ps) | Met::At(ps)) => ps,
            met => panic!("{line}: {met:?}"),
        }
    }

    /// `pin`'s next whole cycle from a rise: its period and its high time, in ps.
    fn cycle(&mut self, pin: &str) -> (u64, u64) {
        self.edge(pin, "low");
        let rise = self.edge(pin, "high");
        let fall = self.edge(pin, "low");
        let next = self.edge(pin, "high");
        (next - rise, fall - rise)
    }

    /// Each warning and error so far, its code and its message.
    fn found(&mut self) -> Vec<String> {
        let Data::Snapshot(snapshot) = self.run("snapshot") else {
            panic!("no snapshot");
        };
        (snapshot.diagnostics.iter())
            .map(|found| {
                let message = found.json["message"].as_str().unwrap();
                format!("{} {message}", found.code)
            })
            .collect()
    }
}

fn near(got: f64, want: f64, within: f64) -> bool {
    (got - want).abs() <= within
}

/// Milliseconds, a little under the time of a sketch's first line. No pin of these scenes moves
/// before it.
const BOOT: u64 = 95;

/// Everything a session over `ms` milliseconds shows: the serial text, each pin's edges once the
/// sketch runs, and the last snapshot. The start is stepped by `boot`, and the rest by `steps` in
/// turn with a snapshot read after each.
fn seen(scene: TempDir, ms: u64, boot: u64, steps: &[u64]) -> (String, Vec<String>, String) {
    let mut session = Session::open(scene);
    while session.at < BOOT * MS {
        let ps = boot.min(BOOT * MS - session.at);
        session.run(&format!("step {ps}ps"));
        session.at += ps;
    }
    let mut edges = Vec::new();
    let mut steps = steps.iter().cycle();
    while session.at < ms * MS {
        let ps = (*steps.next().unwrap()).min(ms * MS - session.at);
        let Data::Stepped(stepped) = session.run(&format!("step {ps}ps")) else {
            panic!("no step");
        };
        session.at += ps;
        assert_eq!(stepped.edges_more, 0);
        edges.extend(stepped.edges.iter().map(|edge| format!("{edge:?}")));
        session.run("snapshot");
    }
    let folder = session.dir.path().display().to_string();
    let snapshot = session.text("snapshot").replace(&folder, "");
    (session.serial(), edges, snapshot)
}

/// The scene is the same run a second time, and stepped in uneven pieces.
fn same_every_way(scene: impl Fn() -> TempDir, ms: u64) {
    let whole = seen(scene(), ms, BOOT * MS, &[100 * US]);
    assert!(!whole.1.is_empty());
    assert_eq!(seen(scene(), ms, BOOT * MS, &[100 * US]), whole);
    let uneven = [100 * US + 13, 41 * US, 57 * US + 1, 1];
    assert_eq!(seen(scene(), ms, 13 * MS + 1, &uneven), whole);
}

/// A 5 V supply beside the chip's 3.3 V one.
const V5: &str = r#""v5": { "type": "./supply", "voltage": "5" },"#;

fn knob() -> TempDir {
    board(
        "analog",
        r#""pot": { "type": "potentiometer-wh148", "resistance": "10k" },
    "r1": { "type": "resistor-axial", "resistance": "330" },
    "led1": { "type": "led-5mm" },"#,
        r#"["mcu.VCC", "pot.b"], ["pot.a", "mcu.GND"], ["pot.wiper", "mcu.GPIO34"],
    ["mcu.GPIO5", "r1.a"], ["r1.b", "led1.anode"], ["led1.cathode", "mcu.GND"],"#,
        "",
    )
}

/// Each position of the knob, and what the sketch reads there.
const KNOB: [(f64, u32); 3] = [(0.5, 1872), (0.2, 640), (0.7, 2688)];

/// A knob in the middle puts 1.65 V on GPIO34, which the sketch reads and turns into the LED's
/// duty. Turned while it runs, the duty follows.
#[test]
fn a_knob_dims_an_led() {
    let mut session = Session::open(knob());
    session.run(r#"step --until serial contains "knob" --timeout 1s"#);
    let text = session.serial();
    let line = text
        .lines()
        .find(|line| line.starts_with("34: "))
        .expect("GPIO34's line");
    let numbers: Vec<f64> = (line[4..].split(|c: char| !c.is_ascii_digit()))
        .filter_map(|word| word.parse().ok())
        .collect();
    assert!(near(numbers[1], 1650.0, 20.0), "{line}");
    for (position, code) in KNOB {
        session.run(&format!("set @pot.position {position}"));
        session.run("step 30ms");
        let (period, high) = session.cycle("GPIO5");
        assert!(near(period as f64, 1e9, 1e4), "{position}: {period} ps");
        let duty = high as f64 / period as f64;
        assert_eq!((duty * 256.0).round(), f64::from(code / 16), "{position}");
        let led = session.text("get @led1");
        // A meter averages the 4.17 mA over 20 ms, which cuts one of its 20 cycles.
        let (_, brightness) = led.split_once("brightness=").expect("a brightness");
        let mut words = brightness.split_whitespace();
        let shown: f64 = words.next().unwrap().parse().unwrap();
        let amps = shown
            * if words.next() == Some("mA") {
                1e-3
            } else {
                1e-6
            };
        let mean = 4.17e-3 * duty;
        assert!(near(amps, mean, mean / 20.0), "{position}: {led}");
    }
}

fn sensor() -> TempDir {
    board(
        "sensor",
        r#""bme": { "type": "gy-bme280" }, "oled": { "type": "oled-ssd1306-128x64" },"#,
        r#"["mcu.VCC", "bme.VCC"], ["mcu.GND", "bme.GND"], ["mcu.GND", "bme.SDO"],
    ["mcu.GPIO21", "bme.SDA"], ["mcu.GPIO22", "bme.SCL"],
    ["mcu.VCC", "oled.VCC"], ["mcu.GND", "oled.GND"],
    ["mcu.GPIO21", "oled.SDA"], ["mcu.GPIO22", "oled.SCL"],"#,
        "",
    )
}

/// A BME280 and an SSD1306 share the I2C bus, and the glass shows what the sensor read.
#[test]
fn a_sensor_s_reading_shows_on_a_display_on_the_same_bus() {
    let mut session = Session::open(sensor());
    let glass = session.dir.path().join("sensor.screen");
    std::fs::write(glass, include_str!("sensor.screen")).unwrap();
    session.all(&[
        "set temperature 31.5",
        "set humidity 40",
        r#"step --until serial contains "done" --timeout 2s"#,
        r#"expect serial contains "sensor: 1""#,
        r#"expect serial contains "display: 1""#,
        "expect @oled.display.screen shows sensor.screen",
        "expect no diagnostics",
    ]);
}

/// The two chips of [`sensor`] alone, on the 4.7 kohm pull-ups of one 3.3 V rail, with `more` on
/// the bus.
fn bus(more: &str) -> TempDir {
    board(
        "sensor",
        r#""bme": { "type": "bme280" }, "oled": { "type": "ssd1306-oled-128x64" },
    "rscl": { "type": "resistor-axial", "resistance": "4.7k" },
    "rsda": { "type": "resistor-axial", "resistance": "4.7k" },
    "rl": { "type": "resistor-axial", "resistance": "10M" },"#,
        &format!(
            r#"["mcu.VCC", "bme.VDD"], ["mcu.VCC", "bme.VDDIO"], ["mcu.GND", "bme.GND"],
    ["mcu.VCC", "bme.CSB"], ["mcu.GND", "bme.SDO"],
    ["mcu.VCC", "oled.VDD"], ["mcu.GND", "oled.VSS"],
    ["mcu.VCC", "oled.RES"],
    ["mcu.GPIO21", "bme.SDI"], ["mcu.GPIO22", "bme.SCK"],
    ["mcu.GPIO21", "oled.SDA"], ["mcu.GPIO22", "oled.SCL"],
    ["mcu.VCC", "rscl.a"], ["rscl.b", "mcu.GPIO22"],
    ["mcu.VCC", "rsda.a"], ["rsda.b", "mcu.GPIO21"], ["rl.a", "mcu.GND"],{more}"#
        ),
        "",
    )
}

/// 10 Mohm from SCL to ground, which has the bus run on its edges.
const LEAK: &str = r#"["rl.b", "mcu.GPIO22"],"#;

/// Every line a session of 300 ms prints, with its time.
fn lines(session: &mut Session) -> Vec<String> {
    let Data::Stepped(stepped) = session.run("step 300ms") else {
        panic!("no step");
    };
    (stepped.changes.iter())
        .map(|change| format!("{change:?}"))
        .collect()
}

/// How often `pin` moved in the last 300 ms.
fn moves(session: &mut Session, pin: &str) -> u64 {
    let Data::Stepped(stepped) = session.run("step 300ms") else {
        panic!("no step");
    };
    let pin = format!("mcu.{pin}");
    let moved = stepped.edge_counts.iter().find(|moved| moved.pin == pin);
    moved.map_or(0, |moved| moved.count as u64)
}

/// An I2C bus told by its events is the same run as the bus on its edges: each byte on `Serial` at
/// the same picosecond, and the same glass.
#[test]
fn an_i2c_bus_told_by_its_events_is_the_same_run() {
    let [whole, edges] = ["", LEAK].map(|more| {
        let mut session = Session::open(bus(more));
        let lines = lines(&mut session);
        let glass = session.text("get @oled.screen");
        session.run("expect no diagnostics");
        (lines, glass)
    });
    assert_eq!(whole, edges);
    let [whole, edges] = ["", LEAK].map(|more| moves(&mut Session::open(bus(more)), "GPIO22"));
    assert!(whole == 0 && edges > 20_000, "{whole} and {edges} edges");
}

fn screen() -> TempDir {
    board(
        "screen",
        r#""lcd": { "type": "lcd-st7789-240x240" },
    "rmiso": { "type": "resistor-axial", "resistance": "10k" },"#,
        r#"["mcu.VCC", "lcd.VCC"], ["mcu.GND", "lcd.GND"], ["mcu.VCC", "lcd.BL"],
    ["mcu.GPIO23", "lcd.DIN"], ["mcu.GPIO18", "lcd.CLK"], ["mcu.GPIO15", "lcd.CS"],
    ["mcu.GPIO2", "lcd.DC"], ["mcu.GPIO4", "lcd.RST"],
    ["mcu.GPIO19", "rmiso.a"], ["rmiso.b", "mcu.VCC"],"#,
        "",
    )
}

/// The ST7789 shows what the sketch drew, corner by corner. The sketch keeps the library's first
/// rotation, which is upside down with the module's header at the bottom, so its (x, y) is the
/// glass's (239 - x, 239 - y). The sketch then looks for an SD card, and there is none.
#[test]
fn an_st7789_shows_what_the_sketch_draws() {
    let mut session = Session::open(screen());
    session.all(&[
        r#"step --until serial contains "card: 0" --timeout 5s"#,
        "expect @lcd.display.screen pixel 239 239 rgb(0,0,255)",
        "expect @lcd.display.screen pixel 219 209 rgb(255,0,0)",
        "expect @lcd.display.screen pixel 160 160 rgb(255,0,0)",
        "expect @lcd.display.screen pixel 159 160 rgb(0,0,255)",
        "expect @lcd.display.screen pixel 1 0 rgb(0,0,255)",
        "expect no diagnostics",
    ]);
}

/// M5GFX draws on an ST7789 over VSPI from the controller's buffer, its two halves in turn, and on
/// an SSD1306 over I2C0, with its own drivers for both. The library's (x, y) on the SSD1306 is the
/// glass's (127 - x, 63 - y).
#[test]
fn m5gfx_draws_on_both_its_screens() {
    let mut session = Session::open(board(
        "m5gfx",
        r#""lcd": { "type": "lcd-st7789-240x240" }, "oled": { "type": "oled-ssd1306-128x64" },"#,
        r#"["mcu.VCC", "lcd.VCC"], ["mcu.GND", "lcd.GND"], ["mcu.VCC", "lcd.BL"],
    ["mcu.GPIO23", "lcd.DIN"], ["mcu.GPIO18", "lcd.CLK"], ["mcu.GPIO15", "lcd.CS"],
    ["mcu.GPIO2", "lcd.DC"], ["mcu.GPIO4", "lcd.RST"],
    ["mcu.VCC", "oled.VCC"], ["mcu.GND", "oled.GND"],
    ["mcu.GPIO21", "oled.SDA"], ["mcu.GPIO22", "oled.SCL"],"#,
        "",
    ));
    session.all(&[
        r#"step --until serial contains "drawn" --timeout 2s"#,
        r#"expect serial contains "lcd 1""#,
        r#"expect serial contains "sprite 1""#,
        r#"expect serial contains "oled 1""#,
        "expect @lcd.display.screen pixel 0 0 rgb(0,0,255)",
        "expect @lcd.display.screen pixel 79 29 rgb(255,0,0)",
        "expect @lcd.display.screen pixel 100 10 rgb(255,0,0)",
        "expect @lcd.display.screen pixel 115 25 rgb(255,255,0)",
        "expect @lcd.display.screen pixel 236 7 rgb(255,255,255)",
        "expect @lcd.display.screen pixel 9 40 rgb(0,255,0)",
        "expect @lcd.display.screen pixel 120 90 rgb(255,255,0)",
        "expect @lcd.display.screen pixel 239 139 rgb(255,0,255)",
        "expect @lcd.display.screen pixel 239 140 rgb(0,0,255)",
        "expect @oled.display.screen pixel 117 53 rgb(255,255,255)",
        "expect @oled.display.screen pixel 97 33 rgb(0,0,0)",
    ]);
}

fn servos() -> TempDir {
    board(
        "servo",
        &format!(r#"{V5} "pan": {{ "type": "servo-sg90" }}, "tilt": {{ "type": "servo-sg90" }},"#),
        r#"["v5.neg", "mcu.GND"], ["v5.pos", "pan.VCC"], ["v5.pos", "tilt.VCC"],
    ["pan.GND", "mcu.GND"], ["tilt.GND", "mcu.GND"],
    ["mcu.GPIO18", "pan.SIGNAL"], ["mcu.GPIO19", "tilt.SIGNAL"],"#,
        "",
    )
}

fn strip() -> TempDir {
    board(
        "pixels",
        r#""stick": { "type": "neopixel-stick-8" },"#,
        r#"["mcu.VCC", "stick.5V"], ["stick.GND", "mcu.GND"],
    ["mcu.GPIO18", "stick.DIN"],"#,
        "",
    )
}

/// The first eight pixels of the strip show the first frame, each its own colour, and then the
/// second, all of one colour. Fed 3.3 V, each pixel says it is under its 3.7 V minimum.
#[test]
fn a_neopixel_strip_shows_each_frame() {
    let mut session = Session::open(strip());
    session.run("step 100ms");
    for (first, last) in [
        ("rgb(0,255,85)", "rgb(7,248,85)"),
        ("rgb(1,2,3)", "rgb(1,2,3)"),
    ] {
        session.all(&[
            &format!("step --until @stick.px8 {last} --timeout 20ms"),
            &format!("expect @stick.px1 {first}"),
        ]);
    }
    let found = session.found();
    assert_eq!(found.len(), 8, "{found:?}");
    for line in found {
        assert!(line.starts_with("rating.supply_low stick."), "{line}");
    }
}

fn ranger(echo: &str) -> TempDir {
    board(
        "ranger",
        &format!(
            r#"{V5} "us": {{ "type": "hc-sr04", "distance": "50cm" }},
    "rtop": {{ "type": "resistor-axial", "resistance": "1k" }},
    "rbot": {{ "type": "resistor-axial", "resistance": "2k" }},
    "rb": {{ "type": "resistor-axial", "resistance": "1k" }},
    "q1": {{ "type": "npn-2n2222-to92" }}, "d1": {{ "type": "diode-1n4007" }},
    "relay": {{ "type": "relay-srd-05vdc-sl-c" }},
    "r1": {{ "type": "resistor-axial", "resistance": "330" }}, "led1": {{ "type": "led-5mm" }},"#
        ),
        &format!(
            r#"["v5.neg", "mcu.GND"], ["v5.pos", "us.VCC"], ["us.GND", "mcu.GND"],
    ["mcu.GPIO18", "us.TRIG"], {echo}
    ["mcu.GPIO23", "rb.a"], ["rb.b", "q1.base"], ["q1.emitter", "mcu.GND"],
    ["q1.collector", "relay.coil_b"], ["relay.coil_a", "v5.pos"],
    ["d1.anode", "relay.coil_b"], ["d1.cathode", "v5.pos"],
    ["relay.COM", "v5.pos"], ["relay.NO", "r1.a"],
    ["r1.b", "led1.anode"], ["led1.cathode", "mcu.GND"],"#
        ),
        "",
    )
}

/// ECHO's 5 V through 1 kohm and 2 kohm, 3.3 V at the pin.
const DIVIDED: &str = r#"["us.ECHO", "rtop.a"], ["rtop.b", "mcu.GPIO19"], ["rbot.a", "mcu.GPIO19"], ["rbot.b", "mcu.GND"],"#;
/// ECHO's 5 V straight into the pin.
const STRAIGHT: &str = r#"["us.ECHO", "mcu.GPIO19"], ["rtop.a", "rbot.a"], ["rtop.b", "mcu.GND"], ["rbot.b", "mcu.GND"],"#;

/// An HC-SR04 measures the distance, and a relay behind a transistor lights a lamp when something
/// comes nearer than 20 cm.
#[test]
fn an_ultrasonic_sensor_closes_a_relay() {
    let mut session = Session::open(ranger(DIVIDED));
    session.all(&[
        "step 400ms",
        r#"expect serial contains "50.3 cm""#,
        "expect @relay open",
        "expect @led1 off",
        "set @us.distance 10cm",
        "step 250ms",
        r#"expect serial contains "10.0 cm""#,
        "expect @relay closed",
        "expect @led1 lit",
        "set @us.distance 1.5m",
        "step 250ms",
        r#"expect serial contains "150.8 cm""#,
        "expect @relay open",
        "expect @led1 off",
        "expect no diagnostics",
    ]);
}

fn counter() -> TempDir {
    board(
        "preferences",
        r#""en": { "type": "tactile-switch-6mm" },"#,
        r#"["mcu.CHIP_PU", "en.a"], ["en.b", "mcu.GND"],"#,
        "",
    )
}

/// `Preferences` keeps its count over the sketch's own restarts and over the EN button.
#[test]
fn preferences_keep_their_count_over_a_restart_and_the_en_button() {
    let mut session = Session::open(counter());
    session.all(&[
        r#"step --until serial contains "boots 3, note was start 2" --timeout 2s"#,
        r#"expect serial contains "boots 1, note was none""#,
        "press @en",
        "step 50ms",
        r#"expect serial not contains "boots 4""#,
        "release @en",
        r#"step --until serial contains "boots 4, note was start 3" --timeout 1s"#,
        "expect no diagnostics",
    ]);
}

/// Milliseconds from now to the start of the blink sketch's first blink.
fn starts(session: &mut Session) -> f64 {
    let line = "step --until @board.GPIO2 high --timeout 200ms";
    let Data::Stepped(stepped) = session.run(line) else {
        panic!("{line} did not step");
    };
    match stepped.met {
        Some(Met::Edge(ps) | Met::At(ps)) => (ps - stepped.from_ps) as f64 / MS as f64,
        met => panic!("{line}: {met:?}"),
    }
}

/// The flash holds the record an upload writes, so the first start is as quick as each later one.
/// Without it the bootloader spends 40 ms on a record of its own.
#[test]
fn a_sketch_starts_as_soon_at_the_first_power_on_as_after_each_later_one() {
    let mut session = Session::open(on_a_switch("blink", ""));
    let first = starts(&mut session);
    session.all(&["set @sw.position 1", "step 1s", "expect @board.3V3 < 1V"]);
    session.run("set @sw.position 3");
    let second = starts(&mut session);
    session.all(&["press @board.sw_en", "step 50ms", "release @board.sw_en"]);
    let reset = starts(&mut session);
    // The board's EN rises some 7 ms after its button lets go.
    assert!(near(first, 99.0, 2.0), "{first} ms");
    assert!(
        near(second, first, 2.0),
        "{second} ms, and {first} ms at first"
    );
    assert!(near(reset, first + 7.0, 3.0), "{reset} ms after the button");
}

/// The record a sketch writes when it updates itself over the air stays through its restart and a
/// power cycle.
#[test]
fn an_update_over_the_air_stays_through_a_restart_and_a_power_cycle() {
    let mut session = Session::open(on_a_switch("updates", ""));
    session.all(&[
        r#"step --until serial contains "runs app1" --timeout 10s"#,
        "step 10ms",
        "set @sw.position 1",
        "step 1s",
        "set @sw.position 3",
        "step 200ms",
    ]);
    let serial = session.serial();
    let runs: Vec<&str> = (serial.lines())
        .filter(|line| line.starts_with("runs ") || line.starts_with("wrote "))
        .collect();
    assert_eq!(runs, ["runs app0", "wrote app1", "runs app1", "runs app1"]);
}

/// A sketch that crashes prints its panic and starts again, and each way it crashed is one
/// `chip.crashed` on the part.
#[test]
fn a_crash_prints_its_panic_and_is_told_on_the_part() {
    let mut session = Session::open(board("crashes", "", "", ""));
    session.all(&[
        r#"step --until serial contains "step 4 after reason 4" --timeout 5s"#,
        r#"expect serial contains "step 1 after reason 3""#,
        "expect serial contains \"Guru Meditation Error: Core  1 panic'ed (StoreProhibited)\"",
        "expect warning chip.crashed @mcu",
    ]);
    let kinds = [
        "StoreProhibited",
        "IllegalInstruction",
        "IntegerDivideByZero",
        "InstrFetchProhibited",
    ];
    let found = session.found();
    assert_eq!(found.len(), kinds.len(), "{found:?}");
    for (line, kind) in found.iter().zip(kinds) {
        let told = format!("chip.crashed mcu crashed with {kind} at 0x");
        assert!(line.starts_with(&told), "{line}");
    }
}

/// The chip's supply through `ohms`, as a thin wire or a weak regulator.
fn weak(dir: TempDir, ohms: &str) -> TempDir {
    let path = dir.path().join("scene.jsonc");
    let scene = std::fs::read_to_string(&path).unwrap();
    let wire = r#"["v3.pos", "mcu.VCC"]"#;
    assert_eq!(scene.matches(wire).count(), 1);
    let scene = scene
        .replace(wire, r#"["v3.pos", "rs.a"], ["rs.b", "mcu.VCC"]"#)
        .replace(
            r#""ren":"#,
            &format!(r#""rs": {{ "type": "resistor-axial", "resistance": "{ohms}" }}, "ren":"#),
        );
    std::fs::write(&path, scene).unwrap();
    dir
}

/// Each mistake names the chip's pin and the number that is past its limit. A pin drives at the
/// 20 mA strength the sketches leave it at: 33 ohm to its supply and 35.4 ohm to ground.
#[test]
fn each_mistake_in_the_wiring_names_the_pin_and_the_number() {
    let load = r#""rl": { "type": "resistor-axial", "resistance": "47" },"#;
    let to_ground = r#"["mcu.GPIO2", "rl.a"], ["rl.b", "mcu.GND"],"#;
    let short = r#"["mcu.GPIO2", "mcu.GND"],"#;
    let tied = r#"["mcu.GPIO4", "mcu.GPIO5"],"#;
    let faults: [(&str, TempDir, &[&str]); 5] = [
        (
            "a pin shorted to ground",
            board("blink", "", short, ""),
            &["rating.current mcu.GPIO2 carries 100 mA RMS"],
        ),
        (
            "two outputs against each other",
            board("fade", "", tied, ""),
            &[
                "rating.current mcu.GPIO5 carries 35 mA RMS",
                "rating.current mcu.GPIO4 carries 39.7 mA RMS",
            ],
        ),
        (
            "a load past the pin's limit",
            board("blink", load, to_ground, ""),
            &["rating.current mcu.GPIO2 carries 41.2 mA RMS"],
        ),
        (
            "5 V on an input",
            ranger(STRAIGHT),
            &["rating.voltage mcu.GPIO19 reaches 5 V over the chip's ground"],
        ),
        (
            "a supply that sags",
            weak(board("blink", "", "", ""), "10"),
            &["rating.supply_low mcu.VCC"],
        ),
    ];
    for (what, scene, told) in faults {
        let mut session = Session::open(scene);
        session.run("step 300ms");
        let found = session.found();
        assert_eq!(found.len(), told.len(), "{what}: {found:?}");
        for (line, start) in found.iter().zip(told) {
            assert!(line.starts_with(start), "{what}: {line}");
        }
    }
}

/// One test for each scene, so they run side by side.
macro_rules! same_every_way {
    ($($name:ident: $scene:expr, $ms:expr;)*) => {
        $(#[test]
        fn $name() {
            same_every_way($scene, $ms);
        })*
    };
}

same_every_way! {
    a_knob_is_the_same_run_every_way: knob, 150;
    a_sensor_is_the_same_run_every_way: sensor, 250;
    a_screen_is_the_same_run_every_way: screen, 420;
    servos_are_the_same_run_every_way: servos, 200;
    a_strip_is_the_same_run_every_way: strip, 150;
    a_ranger_is_the_same_run_every_way: || ranger(DIVIDED), 175;
    a_counter_is_the_same_run_every_way: counter, 300;
    a_night_light_is_the_same_run_every_way: night_light, 400;
}

/// A night light with its button to 3.3 V on GPIO33, pulled down, a relay behind a transistor on
/// GPIO26 and an LED on GPIO18.
fn night_light() -> TempDir {
    board(
        "nightlight",
        &format!(
            r#"{V5} "btn1": {{ "type": "tactile-switch-6mm" }},
    "rdown": {{ "type": "resistor-axial", "resistance": "10k" }},
    "rb": {{ "type": "resistor-axial", "resistance": "1k" }},
    "q1": {{ "type": "npn-2n2222-to92" }}, "d1": {{ "type": "diode-1n4007" }},
    "relay": {{ "type": "relay-srd-05vdc-sl-c" }},
    "r1": {{ "type": "resistor-axial", "resistance": "330" }}, "led1": {{ "type": "led-5mm" }},"#
        ),
        r#"["v5.neg", "mcu.GND"], ["btn1.a", "mcu.VCC"], ["btn1.b", "mcu.GPIO33"],
    ["rdown.a", "mcu.GPIO33"], ["rdown.b", "mcu.GND"],
    ["mcu.GPIO26", "rb.a"], ["rb.b", "q1.base"], ["q1.emitter", "mcu.GND"],
    ["q1.collector", "relay.coil_b"], ["relay.coil_a", "v5.pos"],
    ["d1.anode", "relay.coil_b"], ["d1.cathode", "v5.pos"],
    ["mcu.GPIO18", "r1.a"], ["r1.b", "led1.anode"], ["led1.cathode", "mcu.GND"],"#,
        "",
    )
}

/// The button wakes the chip from a deep sleep, and the sketch reads that cause. The relay and the
/// LED, each on a held pin, stay on through the next sleep and the start that ends it.
#[test]
fn a_button_wakes_a_night_light_whose_relay_stays_closed_asleep() {
    let mut session = Session::open(night_light());
    session.all(&[
        "step 400ms",
        r#"expect serial contains "power, light off""#,
        "expect @relay open",
        "expect @led1 off",
        "press @btn1",
        r#"step --until serial contains "button, light on" --timeout 300ms"#,
        "release @btn1",
        "step 100ms",
        "expect @relay closed",
        "expect @led1 lit",
        "step 10s",
        "expect @relay closed",
        "expect @led1 lit",
        "press @btn1",
        "step 20ms",
        "expect @relay closed",
        "expect @led1 lit",
        r#"step --until serial contains "button, light off" --timeout 300ms"#,
        "release @btn1",
        "step 100ms",
        "expect @relay open",
        "expect @led1 off",
        "expect no diagnostics",
    ]);
}

/// The network of a scene whose servers the sketch talks to.
const NETWORK: &str = r#""network": {
    "aps": { "home": { "ssid": "orbe", "password": "orbe-password" } },
    "hosts": {
      "plain.orbe.test": { "routes": {
        "GET /config": { "json": { "interval_s": 5 } }, "POST /readings": { "status": 201, "body": "ok" },
      } },
      "api.orbe.test": { "tls": true, "routes": {
        "GET /config": { "json": { "interval_s": 5 } }, "POST /readings": { "status": 201, "body": "ok" },
      } },
    },
    "mqtt": { "host": "mqtt.orbe.test", "retained": { "cmd/relay": "off" } },
  },
  "ground""#;

fn servers() -> TempDir {
    let dir = board("servers", "", "", "");
    let path = dir.path().join("scene.jsonc");
    let scene = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, scene.replacen("\"ground\"", NETWORK, 1)).unwrap();
    dir
}

/// The chip's part follows its supply draw. It restarts once and joins the scene's WPA2
/// network, and its sketch gets and posts over HTTP and HTTPS and hears the broker.
#[test]
fn a_sketch_talks_to_the_scene_s_servers() {
    let whole = seen(servers(), 4_450, BOOT * MS, &[50 * MS]);
    for line in [
        "rst:0xc (SW_CPU_RESET)",
        "ip 192.168.1.100",
        "get 200 {\"interval_s\":5}",
        "post 201 ok",
        "mqtt cmd/relay=off retain 1",
        "tls post 201 ok",
        "tls get 200 {\"interval_s\":5}",
        "tls wrong ca -1",
        "done",
    ] {
        assert!(whole.0.contains(line), "no {line}: {}", whole.0);
    }
}
