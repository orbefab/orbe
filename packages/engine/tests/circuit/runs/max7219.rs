//! Circuit-level tests for the MAX7219 LED matrix driver: single chip, 4-chip daisy chain,
//! ISET resistor scaling, intensity/scan-limit/shutdown, missing LOAD, reversed DIN/DOUT,
//! unpowered behavior, and datasheet ratings warnings.

use orbe_engine::Session;
use orbe_engine::blob::Blobs;
use orbe_engine::device::max7219::dot_brightness;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::display::{art, lit_count};
use orbe_engine::name::Name;
use orbe_model::Time;

/// How many of `u1`'s glass pixels read lit.
fn lit_of(session: &Session) -> usize {
    let display = session.display(&Name::new("u1").unwrap()).unwrap();
    lit_count(&display.panel(), &display.pixels())
}

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

fn source(name: &str, net: &str, volts: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": net, "n": "gnd" },
        "voltage": val(volts, "V"),
    })
}

fn steps(name: &str, net: &str, initial: f64, events: &[(u64, f64)]) -> serde_json::Value {
    let events: Vec<_> = events
        .iter()
        .map(|(t, volts)| serde_json::json!({ "t_ps": t, "level": val(*volts, "V") }))
        .collect();
    serde_json::json!({
        "name": name,
        "kind": "voltage_source",
        "pins": { "p": net, "n": "gnd" },
        "voltage": {
            "kind": "steps",
            "initial": val(initial, "V"),
            "events": events,
        },
    })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "resistor",
        "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"),
        "ratings": { "power": null },
    })
}

fn max7219(
    name: &str,
    vcc: &str,
    din: &str,
    clk: &str,
    load: &str,
    dout: &str,
    iset: &str,
) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "max7219",
        "pins": {
            "VCC": vcc, "GND": "gnd", "DIN": din, "CLK": clk,
            "LOAD": load, "DOUT": dout, "ISET": iset,
        },
        "input_threshold": {
            "low": { "value": 0.8, "unit": "V", "typical": val(1.65, "V") },
            "high": { "value": 3.5, "unit": "V", "typical": val(2.65, "V") },
        },
        "dout": {
            "high_drop": val(0.0, "V"), "high_resistance": val(1000.0, "ohm"),
            "low_drop": val(0.0, "V"), "low_resistance": val(250.0, "ohm"),
        },
        "led_forward_voltage": val(1.85, "V"),
        "draw": {
            "shutdown_current": val(0.00015, "A"),
            "logic_current": val(0.008, "A"),
            "holds_above": val(4.0, "V"),
        },
        "ratings": {
            "rail_margin": val(0.3, "V"),
            "supply_voltage": val(6.0, "V"),
            "input_voltage": val(6.0, "V"),
            "supply_current": { "value": 0.5, "unit": "A", "basis": "peak" },
        },
    })
}

struct SpiWave {
    t: u64,
    v_high: f64,
    v_low: f64,
    din: Vec<(u64, f64)>,
    clk: Vec<(u64, f64)>,
    load: Vec<(u64, f64)>,
    din_v: f64,
    clk_v: f64,
    load_v: f64,
}

impl SpiWave {
    fn new() -> Self {
        Self::with_levels(0.0, 5.0)
    }

    fn with_levels(v_low: f64, v_high: f64) -> Self {
        Self {
            t: 1_000_000, // 1 us
            v_high,
            v_low,
            din: Vec::new(),
            clk: Vec::new(),
            load: Vec::new(),
            din_v: v_low,
            clk_v: v_low,
            load_v: v_high,
        }
    }

    fn set_din(&mut self, v: f64) {
        if (self.din_v - v).abs() > 1e-6 {
            self.din.push((self.t, v));
            self.din_v = v;
        }
    }

    fn set_clk(&mut self, v: f64) {
        if (self.clk_v - v).abs() > 1e-6 {
            self.clk.push((self.t, v));
            self.clk_v = v;
        }
    }

    fn set_load(&mut self, v: f64) {
        if (self.load_v - v).abs() > 1e-6 {
            self.load.push((self.t, v));
            self.load_v = v;
        }
    }

    /// Shifts one or more 16-bit words (chain order: farthest chip first) and optionally pulses LOAD.
    fn send(&mut self, words: &[u16], pulse_load: bool) {
        const STEP: u64 = 1_000_000; // 1 us per half-clock
        let (lo, hi) = (self.v_low, self.v_high);
        if pulse_load {
            self.set_load(lo);
            self.t += STEP;
        }
        for &word in words {
            for bit in (0..16).rev() {
                let v = if (word >> bit) & 1 != 0 { hi } else { lo };
                self.set_din(v);
                self.t += STEP;
                self.set_clk(hi);
                self.t += STEP;
                self.set_clk(lo);
                self.t += STEP;
            }
        }
        if pulse_load {
            self.set_load(hi);
            self.t += STEP * 2;
        }
    }
}

fn run_session(doc: serde_json::Value) -> Session {
    let json = serde_json::to_vec(&doc).unwrap();
    let netlist = orbe_engine::netlist::parse_with(&json, &Blobs::new()).expect("valid netlist");
    let mut session = Session::open(netlist).expect("open session");
    let stop = doc["analysis"]["transient"]["stop_ps"].as_u64().unwrap();
    session.advance_to(Time::from_ps(stop));
    session
}

#[test]
fn single_chip_rset_intensity_scan_and_shutdown_work_end_to_end() {
    let run_with = |rset: f64, intensity: u16, scan: u16, shutdown: bool| {
        let mut wave = SpiWave::new();
        wave.send(&[0x0C01], true); // wake
        wave.send(&[0x0B00 | scan], true);
        wave.send(&[0x0A00 | intensity], true);
        wave.send(&[0x01FF], true); // row 0 all lit
        wave.send(&[0x08AA], true); // row 7 alternating
        if shutdown {
            wave.send(&[0x0C00], true);
        }
        let stop = wave.t + 10_000_000;
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
            "ground": "gnd",
            "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
            "parts": [
                source("v_vcc", "vcc", 5.0),
                steps("v_din", "din", 0.0, &wave.din),
                steps("v_clk", "clk", 0.0, &wave.clk),
                steps("v_load", "load", 5.0, &wave.load),
                resistor("rset", "vcc", "iset", rset),
                max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
            ],
        });
        let session = run_session(doc);
        assert!(
            session.diagnostics().is_empty(),
            "{:?}",
            session.diagnostics()
        );
        let disp = session.display(&Name::new("u1").unwrap()).unwrap();
        let panel = disp.panel();
        let frame = disp.image();
        let px = disp.pixels();
        let grid = dot_brightness(&panel, &frame);
        (lit_count(&panel, &px), art(&panel, &px), grid[0][0])
    };

    let (lit_hi, rows, bright_hi) = run_with(10_000.0, 15, 7, false);
    assert_eq!(lit_hi, 12);
    assert!(rows.starts_with("########\n"), "{rows}");
    assert!(rows.ends_with("#.#.#.#.\n"), "{rows}");

    // Lower intensity lowers brightness by 31/1
    let (lit_lo, _, bright_lo) = run_with(10_000.0, 0, 7, false);
    assert_eq!(lit_lo, 12);
    assert!(
        (bright_hi / bright_lo - 31.0).abs() < 0.2,
        "{bright_hi} vs {bright_lo}"
    );

    // Larger RSET (28k vs 10k) reduces current
    let (_, _, bright_28k) = run_with(28_000.0, 15, 7, false);
    assert!(bright_28k < bright_hi * 0.6, "{bright_28k} vs {bright_hi}");

    // Scan limit 3 (4 digits) blanks row 7 and doubles row 0 brightness
    let (lit_scan, _, bright_scan) = run_with(10_000.0, 15, 3, false);
    assert_eq!(lit_scan, 8);
    assert!(
        (bright_scan / bright_hi - 2.0).abs() < 0.05,
        "{bright_scan} vs {bright_hi}"
    );

    // Shutdown blanks everything
    let (lit_off, _, bright_off) = run_with(10_000.0, 15, 7, true);
    assert_eq!(lit_off, 0);
    assert_eq!(bright_off, 0.0);
}

#[test]
fn four_chained_chips_shift_distinct_rows_via_dout() {
    let mut wave = SpiWave::new();
    // Broadcast wake, scan=7, intensity=8 to all 4 chips
    wave.send(&[0x0C01, 0x0C01, 0x0C01, 0x0C01], true);
    wave.send(&[0x0B07, 0x0B07, 0x0B07, 0x0B07], true);
    wave.send(&[0x0A08, 0x0A08, 0x0A08, 0x0A08], true);
    // Distinct row 0 per chip: shifted farthest-first -> u4=0x81, u3=0x42, u2=0x24, u1=0x18
    wave.send(&[0x0181, 0x0142, 0x0124, 0x0118], true);

    let stop = wave.t + 10_000_000;
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "din", "clk", "load", "d01", "d12", "d23", "dout", "i1", "i2", "i3", "i4"],
        "parts": [
            source("v_vcc", "vcc", 5.0),
            steps("v_din", "din", 0.0, &wave.din),
            steps("v_clk", "clk", 0.0, &wave.clk),
            steps("v_load", "load", 5.0, &wave.load),
            resistor("r1", "vcc", "i1", 10_000.0),
            resistor("r2", "vcc", "i2", 10_000.0),
            resistor("r3", "vcc", "i3", 10_000.0),
            resistor("r4", "vcc", "i4", 10_000.0),
            max7219("u1", "vcc", "din", "clk", "load", "d01", "i1"),
            max7219("u2", "vcc", "d01", "clk", "load", "d12", "i2"),
            max7219("u3", "vcc", "d12", "clk", "load", "d23", "i3"),
            max7219("u4", "vcc", "d23", "clk", "load", "dout", "i4"),
        ],
    });
    let session = run_session(doc);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
    for (name, expected_row0) in [
        ("u1", "...##..."),
        ("u2", "..#..#.."),
        ("u3", ".#....#."),
        ("u4", "#......#"),
    ] {
        let disp = session.display(&Name::new(name).unwrap()).unwrap();
        let rows = art(&disp.panel(), &disp.pixels());
        assert_eq!(
            rows.lines().next().unwrap(),
            expected_row0,
            "{name}: {rows}"
        );
    }
}

#[test]
fn missing_load_reversed_din_dout_and_unpowered_leave_matrix_blank() {
    // 1) Missing LOAD: words shifted in without LOAD rising edge never latch
    let mut wave = SpiWave::new();
    wave.send(&[0x0C01], false);
    wave.send(&[0x01FF], false);
    let stop = wave.t + 10_000_000;
    let missing_load = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
        "parts": [
            source("v_vcc", "vcc", 5.0),
            steps("v_din", "din", 0.0, &wave.din),
            steps("v_clk", "clk", 0.0, &wave.clk),
            source("v_load", "load", 0.0), // held low forever
            resistor("rset", "vcc", "iset", 10_000.0),
            max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
        ],
    });
    let s = run_session(missing_load);
    assert_eq!(lit_of(&s), 0);

    // 2) Reversed DIN/DOUT: MCU drives DOUT while DIN sits at GND -> matrix stays blank
    let mut wave2 = SpiWave::new();
    wave2.send(&[0x0C01], true);
    wave2.send(&[0x01FF], true);
    let stop2 = wave2.t + 10_000_000;
    let reversed = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop2, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "sig", "clk", "load", "iset"],
        "parts": [
            source("v_vcc", "vcc", 5.0),
            steps("v_sig", "sig", 0.0, &wave2.din),
            steps("v_clk", "clk", 0.0, &wave2.clk),
            steps("v_load", "load", 5.0, &wave2.load),
            resistor("rset", "vcc", "iset", 10_000.0),
            // DIN wired to gnd, DOUT wired to sig!
            max7219("u1", "vcc", "gnd", "clk", "load", "sig", "iset"),
        ],
    });
    let s2 = run_session(reversed);
    assert_eq!(lit_of(&s2), 0);

    // 3) Unpowered (0 V): stays blank and draws nothing
    let unpowered = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop2, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
        "parts": [
            source("v_vcc", "vcc", 0.0),
            steps("v_din", "din", 0.0, &wave2.din),
            steps("v_clk", "clk", 0.0, &wave2.clk),
            steps("v_load", "load", 5.0, &wave2.load),
            resistor("rset", "vcc", "iset", 10_000.0),
            max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
        ],
    });
    let s3 = run_session(unpowered);
    assert_eq!(lit_of(&s3), 0);
}

#[test]
fn outside_datasheet_supply_and_current_keep_working_and_warn() {
    // 6.5 V supply (> 6 V abs max) + tiny 1 kohm RSET (> 500 mA display test) -> warns and keeps working
    let mut wave = SpiWave::new();
    wave.send(&[0x0F01], true); // display test: all 64 LEDs at 31/32
    let stop = wave.t + 20_000_000;
    let doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
        "parts": [
            source("v_vcc", "vcc", 6.5),
            steps("v_din", "din", 0.0, &wave.din),
            steps("v_clk", "clk", 0.0, &wave.clk),
            steps("v_load", "load", 5.0, &wave.load),
            resistor("rset", "vcc", "iset", 1_000.0),
            max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
        ],
    });
    let s = run_session(doc);
    // Keeps working: all 64 LEDs lit, and dot current readback does not clip at 65.535 mA!
    let disp = s.display(&Name::new("u1").unwrap()).unwrap();
    let panel = disp.panel();
    let frame = disp.image();
    assert_eq!(lit_count(&panel, &disp.pixels()), 64);
    let dot_a = dot_brightness(&panel, &frame)[0][0];
    assert!(
        dot_a > 0.0656 && (dot_a - 0.06592).abs() < 0.0005,
        "expected unclipped ~65.9 mA/dot, got {dot_a}"
    );
    let has_v = s
        .diagnostics()
        .iter()
        .any(|d| matches!(d, Diagnostic::RatingVoltage(_)));
    let has_i = s
        .diagnostics()
        .iter()
        .any(|d| matches!(d, Diagnostic::RatingCurrent(_)));
    assert!(
        has_v,
        "expected supply voltage rating warning: {:?}",
        s.diagnostics()
    );
    assert!(
        has_i,
        "expected supply current rating warning: {:?}",
        s.diagnostics()
    );
}

#[test]
fn exact_vih_3v5_and_vil_0v8_work_while_3v3_logic_runs_typical_and_warns_each_pin_once() {
    let run_levels = |v_low: f64, v_high: f64, typical: bool| {
        let mut wave = SpiWave::with_levels(v_low, v_high);
        for word in [0x0C01, 0x0B07, 0x0A0F, 0x01FF] {
            wave.send(&[word], true);
        }
        let stop = wave.t + 10_000_000;
        let mut chip = max7219("u1", "vcc", "din", "clk", "load", "dout", "iset");
        if !typical {
            chip["input_threshold"] =
                serde_json::json!({ "low": val(0.8, "V"), "high": val(3.5, "V") });
        }
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
            "ground": "gnd",
            "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
            "parts": [
                source("v_vcc", "vcc", 5.0),
                steps("v_din", "din", v_low, &wave.din),
                steps("v_clk", "clk", v_low, &wave.clk),
                steps("v_load", "load", v_high, &wave.load),
                resistor("rset", "vcc", "iset", 10_000.0),
                chip,
            ],
        });
        let s = run_session(doc);
        let lit = lit_of(&s);
        (lit, s.diagnostics())
    };

    // Exact datasheet VIH = 3.50 V and VIL = 0.80 V work cleanly with no warnings.
    let (lit_exact, diags_exact) = run_levels(0.80, 3.50, true);
    assert_eq!(lit_exact, 8);
    assert!(diags_exact.is_empty(), "{diags_exact:?}");

    // 3.3 V logic (ESP32-S3 driving a 5 V MAX7219) sits in (0.8 V, 3.5 V), outside the
    // guarantee. The typical part switches near 2.65 V, so the matrix lights, and each of
    // DIN, CLK and LOAD warns chip.input_level once.
    let (lit_3v3, diags_3v3) = run_levels(0.0, 3.30, true);
    assert_eq!(lit_3v3, 8);
    let mut pins: Vec<String> = diags_3v3
        .iter()
        .map(|d| match d {
            Diagnostic::ChipInputLevel(level) => {
                assert!((level.volts - 3.3).abs() < 1e-3, "{level:?}");
                assert_eq!((level.low, level.high), (0.8, 3.5));
                level.pin.to_string()
            }
            other => panic!("expected only chip.input_level at 3.3 V: {other:?}"),
        })
        .collect();
    pins.sort();
    assert_eq!(pins, ["#u1.pin.CLK", "#u1.pin.DIN", "#u1.pin.LOAD"]);

    // A card with no typical switches at its guaranteed limits and checks no band, so 3.3 V
    // never reads high and the matrix stays dark.
    let (lit_plain, diags_plain) = run_levels(0.0, 3.30, false);
    assert_eq!(lit_plain, 0);
    assert!(diags_plain.is_empty(), "{diags_plain:?}");

    // A normal RC edge (10 kohm + 20 pF, ~200 ns across 0.8 V..3.5 V, like a BSS138 level
    // shifter) does not false-alarm on chip.input_level.
    let mut rc_wave = SpiWave::new();
    for word in [0x0C01, 0x0B07, 0x0A0F, 0x01FF] {
        rc_wave.send(&[word], true);
    }
    let rc_stop = rc_wave.t + 10_000_000;
    let rc_doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": rc_stop, "max_step_ps": 10_000_000u64, "grid_ps": 10_000_000u64 } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "din_src", "din", "clk", "load", "dout", "iset"],
        "parts": [
            source("v_vcc", "vcc", 5.0),
            steps("v_din", "din_src", 0.0, &rc_wave.din),
            resistor("r_din", "din_src", "din", 10_000.0),
            {
                "name": "c_din",
                "kind": "capacitor",
                "pins": { "a": "din", "b": "gnd" },
                "capacitance": val(20e-12, "F"),
                "initial": null,
            },
            steps("v_clk", "clk", 0.0, &rc_wave.clk),
            steps("v_load", "load", 5.0, &rc_wave.load),
            resistor("rset", "vcc", "iset", 10_000.0),
            max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
        ],
    });
    let s_rc = run_session(rc_doc);
    assert_eq!(lit_of(&s_rc), 8);
    assert!(s_rc.diagnostics().is_empty(), "{:?}", s_rc.diagnostics());
}

#[test]
fn supply_dip_retains_registers_down_to_2v_and_resets_below_2v() {
    let run_dip = |dip_v: f64| {
        let mut wave = SpiWave::new();
        for word in [0x0C01, 0x0B07, 0x0A0F, 0x01FF] {
            wave.send(&[word], true);
        }
        let dip_start = wave.t + 5_000_000;
        let dip_end = dip_start + 10_000_000;
        let stop = dip_end + 10_000_000;
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": stop, "max_step_ps": 1_000_000u64, "grid_ps": 5_000_000u64 } },
            "ground": "gnd",
            "nets": ["gnd", "vcc", "din", "clk", "load", "dout", "iset"],
            "parts": [
                steps("v_vcc", "vcc", 5.0, &[(dip_start, dip_v), (dip_end, 5.0)]),
                steps("v_din", "din", 0.0, &wave.din),
                steps("v_clk", "clk", 0.0, &wave.clk),
                steps("v_load", "load", 5.0, &wave.load),
                resistor("rset", "vcc", "iset", 10_000.0),
                max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
            ],
        });
        let s = run_session(doc);
        assert!(
            s.diagnostics().is_empty(),
            "dip={dip_v}V: {:?}",
            s.diagnostics()
        );
        lit_of(&s)
    };

    for dip in [3.999, 3.3, 2.5, 2.0, 1.8] {
        assert_eq!(run_dip(dip), 8, "dip={dip}V should retain registers");
    }
    assert_eq!(
        run_dip(1.7),
        0,
        "dip=1.7V below 1.8 V release floor should reset"
    );
}

#[test]
fn operating_point_and_first_sample_drive_dout_and_iset_without_draw() {
    let make = |analysis: serde_json::Value| {
        serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": analysis,
            "ground": "gnd",
            "nets": ["gnd", "vcc", "dout", "iset"],
            "parts": [
                source("v_vcc", "vcc", 5.0),
                resistor("r_dout", "vcc", "dout", 10_000.0),
                resistor("rset", "vcc", "iset", 10_000.0),
                {
                    "name": "u1",
                    "kind": "max7219",
                    "pins": {
                        "VCC": "vcc", "GND": "gnd", "DIN": "gnd", "CLK": "gnd",
                        "LOAD": "vcc", "DOUT": "dout", "ISET": "iset",
                    },
                    "input_threshold": { "low": val(0.8, "V"), "high": val(3.5, "V") },
                    "dout": {
                        "high_drop": val(0.0, "V"), "high_resistance": val(1000.0, "ohm"),
                        "low_drop": val(0.0, "V"), "low_resistance": val(250.0, "ohm"),
                    },
                    "led_forward_voltage": val(1.85, "V"),
                },
            ],
        })
    };
    let expected_dout = 5.0 * 250.0 / 10_250.0;
    let expected_iset = 1.188 + (5.0 - 1.188) * 100.0 / 10_100.0;

    let op_run = orbe_engine::run(
        &serde_json::to_vec(&make(serde_json::json!({ "op": {} }))).unwrap(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let op_obs: serde_json::Value =
        serde_json::from_slice(op_run.folder.file("observations.json").unwrap()).unwrap();
    let op_dout = op_obs["op"]["#net.dout"].as_f64().unwrap();
    let op_iset = op_obs["op"]["#net.iset"].as_f64().unwrap();
    assert!(
        (op_dout - expected_dout).abs() < 1e-6,
        "op DOUT {op_dout} vs {expected_dout}"
    );
    assert!(
        (op_iset - expected_iset).abs() < 1e-6,
        "op ISET {op_iset} vs {expected_iset}"
    );

    let tran = make(serde_json::json!({
        "transient": { "stop_ps": 1_000_000_000u64, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64 }
    }));
    let done = orbe_engine::run(
        &serde_json::to_vec(&tran).unwrap(),
        orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
    );
    let obs: serde_json::Value =
        serde_json::from_slice(done.folder.file("observations.json").unwrap()).unwrap();
    assert!((obs["op"]["#net.dout"].as_f64().unwrap() - expected_dout).abs() < 1e-6);
    assert!((obs["op"]["#net.iset"].as_f64().unwrap() - expected_iset).abs() < 1e-6);

    let index: serde_json::Value =
        serde_json::from_slice(done.folder.file("traces/index.json").unwrap()).unwrap();
    let rows = index["rows"].as_u64().unwrap() as usize;
    let raw = done.folder.file("traces/analog.f64").unwrap();
    let col = |name: &str| {
        let idx = index["analog"]["columns"]
            .as_array()
            .unwrap()
            .iter()
            .position(|entry| entry["ref"] == name)
            .unwrap();
        raw.as_chunks::<8>()
            .0
            .iter()
            .skip(idx * rows)
            .take(2)
            .map(|&chunk| f64::from_le_bytes(chunk))
            .collect::<Vec<_>>()
    };
    let dout = col("#net.dout");
    let iset = col("#net.iset");
    assert!(
        (dout[0] - expected_dout).abs() < 1e-6 && (dout[1] - expected_dout).abs() < 1e-6,
        "DOUT trace[0..2] = {dout:?}"
    );
    assert!(
        (iset[0] - expected_iset).abs() < 1e-6 && (iset[1] - expected_iset).abs() < 1e-6,
        "ISET trace[0..2] = {iset:?}"
    );
}

/// A supply held 5% over the part's 4 V minimum for 5 ms is near it, and runs clean. One 15%
/// over is not near.
#[test]
fn a_supply_held_just_over_its_minimum_is_near_and_one_well_clear_is_not() {
    let near_at = |volts: f64| {
        let mut chip = max7219("u1", "vcc", "gnd", "gnd", "gnd", "dout", "iset");
        chip["ratings"]["supply_min"] = val(4.0, "V");
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": 5_000_000_000u64, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64 } },
            "ground": "gnd",
            "nets": ["gnd", "vcc", "dout", "iset"],
            "parts": [
                source("v_vcc", "vcc", volts),
                resistor("rset", "vcc", "iset", 10_000.0),
                chip,
            ],
        });
        let s = run_session(doc);
        assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
        s.near()
            .into_iter()
            .filter(|n| n.limit == orbe_engine::near::Limit::SupplyMin)
            .collect::<Vec<_>>()
    };
    let near = near_at(4.2);
    assert_eq!(near.len(), 1, "{near:?}");
    assert_eq!(near[0].subject.to_string(), "#u1.pin.VCC");
    assert!((near[0].reading - 4.2).abs() < 1e-3, "{near:?}");
    assert_eq!(near[0].value, 4.0);
    assert!((near[0].share - 0.05).abs() < 1e-3, "{near:?}");
    assert!(near_at(4.6).is_empty());
}

/// The `atmega-button` fixture with a sketch that never sets a port, so every pin of the
/// ATmega stays an input with its pull-up off, and only its leakage holds a pin no other part
/// drives. PB5 keeps the fixture's LED and 220 ohm to ground, as a Nano's D13 does.
fn idle_atmega(stop_ps: u64) -> serde_json::Value {
    let text = std::fs::read_to_string(crate::runs::common::repo(
        "packages/engine/tests/circuits/atmega-button/netlist.json",
    ))
    .unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    doc["analysis"]["transient"] = serde_json::json!({
        "stop_ps": stop_ps, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64
    });
    // `ldi`, `ldi`, then `adiw` and `brne` 65,536 times, then `in r16,PIND` on a loop. No port
    // is ever set.
    let parts = doc["parts"].as_array_mut().unwrap();
    for part in parts.iter_mut() {
        if part["name"] == "u1" {
            part["firmware"] = ":0C00000080E090E00196F1F709B1FECF1E\n:00000001FF\n".into();
        }
    }
    doc
}

fn add(doc: &mut serde_json::Value, nets: &[&str], parts: Vec<serde_json::Value>) {
    let have = doc["nets"].as_array_mut().unwrap();
    for net in nets {
        have.push((*net).into());
    }
    doc["parts"].as_array_mut().unwrap().extend(parts);
}

fn switch(name: &str, a: &str, events: &[(u64, &str)]) -> serde_json::Value {
    let events: Vec<_> = events
        .iter()
        .map(|(t, state)| serde_json::json!({ "t_ps": t, "state": state }))
        .collect();
    serde_json::json!({
        "name": name, "kind": "switch", "pins": { "a": a, "b": "gnd" },
        "on_resistance": val(0.1, "ohm"), "off_resistance": val(1e9, "ohm"),
        "initial": "open", "events": events, "bounce": null,
    })
}

fn input_levels(diagnostics: &[Diagnostic]) -> Vec<String> {
    let mut pins: Vec<String> = diagnostics
        .iter()
        .filter_map(|d| match d {
            Diagnostic::ChipInputLevel(level) => Some(level.pin.to_string()),
            _ => None,
        })
        .collect();
    pins.sort();
    pins
}

/// A 3.3 V level held in the 5 V matrix's band warns whatever an MCU input on its net does. An
/// ideal 3.3 V square on DIN shares its net with the ATmega's PD3, and a 4.7 kohm pull-up to
/// 3.3 V holds CLK, with PD4 on it, until a switch pulls it low, as an I2C line does. Each
/// warns once. LOAD sits on PB5, held only by the off port's leakage against the LED to
/// ground, as a Nano's D13 is in its reset, and never warns.
#[test]
fn a_level_a_source_or_a_pull_up_holds_warns_with_an_mcu_input_on_its_net() {
    let mut doc = idle_atmega(12_000_000_000);
    let square: Vec<(u64, f64)> = (1..=20)
        .map(|i| (i * 200_000_000, if i % 2 == 1 { 3.3 } else { 0.0 }))
        .collect();
    add(
        &mut doc,
        &["v33", "dout", "iset"],
        vec![
            steps("v_din", "pd3", 0.0, &square),
            source("v_33", "v33", 3.3),
            resistor("r_pull", "v33", "pd4", 4_700.0),
            switch(
                "sw_clk",
                "pd4",
                &[(3_000_000_000, "closed"), (3_400_000_000, "open")],
            ),
            resistor("rset", "vcc", "iset", 10_000.0),
            max7219("m1", "vcc", "pd3", "pd4", "pb5", "dout", "iset"),
        ],
    );
    let s = run_session(doc);
    assert_eq!(
        input_levels(&s.diagnostics()),
        ["#m1.pin.CLK", "#m1.pin.DIN"],
        "{:?}",
        s.diagnostics()
    );
}

/// An input whose typical part switches inside its band keeps its start state while only an
/// off port's leakage holds it, though the leakage sits past the typical point: DIN on PD6
/// reads low throughout. A divider that holds CLK at the same 2.5 V drives it, so the typical
/// part reads it high.
#[test]
fn an_undriven_input_keeps_its_start_state_and_a_driven_one_switches_where_a_typical_part_does() {
    let mut doc = idle_atmega(2_000_000_000);
    let mut chip = max7219("m2", "vcc", "pd6", "pd7", "gnd", "dout", "iset");
    chip["input_threshold"] = serde_json::json!({
        "low": { "value": 0.8, "unit": "V", "typical": val(2.0, "V") },
        "high": { "value": 3.5, "unit": "V", "typical": val(2.2, "V") },
    });
    add(
        &mut doc,
        &["dout", "iset"],
        vec![
            resistor("r_top", "vcc", "pd7", 10_000.0),
            resistor("r_bottom", "pd7", "gnd", 10_000.0),
            resistor("rset", "vcc", "iset", 10_000.0),
            chip,
        ],
    );
    let s = run_session(doc);
    let logic = |signal: &str| {
        s.level(&orbe_engine::name::Ref::Logic(
            Name::new("m2").unwrap(),
            Name::new(signal).unwrap(),
        ))
        .unwrap()
    };
    let pd6: orbe_engine::name::Ref = "#net.pd6".parse().unwrap();
    let din = s.probe().unwrap().get(&pd6).unwrap().get();
    assert!((din - 2.5).abs() < 0.1, "DIN floats at {din} V");
    assert_eq!(logic("DIN"), orbe_engine::logic::Level::Low);
    assert_eq!(logic("CLK"), orbe_engine::logic::Level::High);
}

/// A lit part reads `V+` for its segment current at the landing where each `LOAD` rise latches,
/// and holds it until the next, or until the rail moves it past `ISEG_HOLD`, where it lands and
/// takes the rail. Here a source behind 2 ohm and 100 uF sags 5.0 to 4.7 V between writes. The
/// dots follow the sag in steps of the bound, each within it of the sheet at the present rail,
/// and runs with steps of 10 us, 1 us and 0.37 us show the same current and dots at every read.
#[test]
fn a_lit_part_holds_the_rail_within_the_bound_wherever_the_run_lands() {
    use orbe_engine::device::max7219::{ISEG_HOLD, iseg};
    use orbe_engine::name::Ref;
    let mut wave = SpiWave::new();
    for word in [0x0C01, 0x0B07, 0x0A06, 0x01FF] {
        wave.send(&[word], true);
    }
    let sag = wave.t + 5_000_000;
    // Ten time constants of 2 ohm and 100 uF.
    wave.t = sag + 2_000_000_000;
    let settled = wave.t;
    wave.send(&[0x0000], true);
    let stop = wave.t + 5_000_000;
    let reads = [
        sag - 1_000_000,
        sag + 50_000_000,
        sag + 250_000_000,
        settled,
        stop,
    ];
    let run = |max_step_ps: u64| {
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": { "transient": { "stop_ps": stop, "max_step_ps": max_step_ps, "grid_ps": max_step_ps } },
            "ground": "gnd",
            "nets": ["gnd", "src", "vcc", "din", "clk", "load", "dout", "iset"],
            "parts": [
                steps("v_src", "src", 5.0, &[(sag, 4.7)]),
                resistor("r_src", "src", "vcc", 2.0),
                {
                    "name": "c_bulk",
                    "kind": "capacitor",
                    "pins": { "a": "vcc", "b": "gnd" },
                    "capacitance": val(100e-6, "F"),
                    "initial": null,
                },
                steps("v_din", "din", 0.0, &wave.din),
                steps("v_clk", "clk", 0.0, &wave.clk),
                steps("v_load", "load", 5.0, &wave.load),
                resistor("rset", "vcc", "iset", 10_000.0),
                max7219("u1", "vcc", "din", "clk", "load", "dout", "iset"),
            ],
        });
        let json = serde_json::to_vec(&doc).unwrap();
        let netlist = orbe_engine::netlist::parse_with(&json, &Blobs::new()).unwrap();
        let mut session = Session::open(netlist).unwrap();
        let (vcc, iset): (Ref, Ref) = ("#net.vcc".parse().unwrap(), "#net.iset".parse().unwrap());
        let mut seen = Vec::new();
        for &t in &reads {
            session.advance_to(Time::from_ps(t));
            let probe = session.probe().unwrap();
            let sheet = iseg(
                probe.get(&vcc).unwrap().get(),
                probe.get(&iset).unwrap().get(),
                1.85,
            );
            let display = session.display(&Name::new("u1").unwrap()).unwrap();
            let panel = display.panel();
            let held = f64::from(panel.settings.get("iseg_10ua").unwrap()) * 1e-5;
            // The held value rounds to 10 uA in the panel.
            assert!(
                (held - sheet).abs() <= ISEG_HOLD * sheet + 5e-6,
                "{max_step_ps} ps steps at {t} ps: held {held} A, sheet {sheet} A"
            );
            seen.push((
                panel.settings.get("iseg_10ua").unwrap(),
                panel.settings.get("dot_ua").unwrap(),
                display.pixels(),
            ));
        }
        seen
    };
    let coarse = run(10_000_000);
    let (before, after) = (&coarse[0], &coarse[3]);
    let ratio = f64::from(after.0) / f64::from(before.0);
    assert!((0.91..0.93).contains(&ratio), "{before:?} {after:?}");
    assert_ne!(
        after.2, before.2,
        "the sag dims the dots before the next write"
    );
    assert_eq!(run(1_000_000), coarse);
    assert_eq!(run(370_000), coarse);
}
