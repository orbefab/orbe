//! End-to-end 1-Wire bus tests on a real MNA circuit: open-drain `DQ` with a 4.7 kohm pull-up
//! resistor, bus capacitance, fixed DS18B20 `VIL`/`VIH` thresholds, supply gating, wired-AND
//! multi-device ROM search, early reset during read-0, mid-transfer supply loss, and split/rewind
//! determinism.
//!
//! All electrical and protocol timings cite the Maxim Integrated DS18B20 datasheet (Rev 042208,
//! pp. 1, 9, 11, 13, 15-17, 19-20; identical in ADI/Maxim 19-7487 Rev 6).

use orbe_model::{
    Cx, Device, Drive, Drives, Error, Levels, OneWireTarget, Params, Slot, State, Stop, Time,
};

use super::active::{NS, US, capacitor, net, resistor, run_active, scripted, volts};
use super::fixtures::{open, transient};
use super::session::{Rng, assert_same_folder, finish};
use crate::active::native::Native;
use crate::active::onewire::{
    Bus, Engine, PRESENCE_DELAY_PS, PRESENCE_LOW_PS, READ_HOLD_PS, RESET_MIN_PS,
};
use crate::active::script::Op;
use crate::active::{self, Core, Output, Stage, Takes};
use crate::mna::Node;
use crate::name::Name;
use crate::netlist::{Contact, Netlist};
use crate::session::{BUDGET, Input, Session, Setting, State as SessionState};
use crate::watch::{Signal, Watch};

/// 4.7 kohm external pull-up resistor on `DQ` (DS18B20 Rev 042208, p. 1, 9).
const PULL_UP_OHM: f64 = 4_700.0;
/// 100 pF bus capacitance: RC rise time ~470 ns, well below `tINIT` and `tPDHIGH`.
const BUS_CAP_F: f64 = 100e-12;
/// 100 ohm open-drain low stage (`VOL = 0.4 V` at `IL = 4 mA`, DS18B20 p. 9 Fig. 10, p. 19).
const DRAIN_OHM: f64 = 100.0;
/// Fixed input thresholds vs `GND`: `VIL = 0.8 V`, `VIH = 2.2 V` (DS18B20 p. 19).
const VIL_V: f64 = 0.8;
const VIH_V: f64 = 2.2;

/// `OneWire.cpp` v2.3.8 write/read timings, all inside DS18B20 p. 15-17, 20 limits:
/// - Reset low: 480 us (`tRSTL >= 480 us`, p. 20; stock `OneWire` 2.3.8 on 16 MHz AVR drives
///   479.25 us when no timer0 ISR lands inside `delayMicroseconds(480)`)
/// - Write-1 low: 10 us (`tLOW1` 1-15 us, p. 20), slot 65 us (`tSLOT >= 60 us`)
/// - Write-0 low: 65 us (`tLOW0` 60-120 us, p. 20), slot 70 us
/// - Read init low: 2 us (`tINIT >= 1 us`, p. 16-17, 20), sample at 13 us (`tRDV <= 15 us`), slot 66 us
const MASTER_RESET_LOW: u64 = 480 * US;
const WRITE_1_LOW: u64 = 10 * US;
const WRITE_1_SLOT: u64 = 65 * US;
const WRITE_0_LOW: u64 = 65 * US;
const WRITE_0_SLOT: u64 = 70 * US;
const READ_INIT_LOW: u64 = 2 * US;
const READ_SAMPLE_OFFSET: u64 = 13 * US;
const READ_SLOT: u64 = 66 * US;

/// Commands recognized by [`TestSlave`].
const CMD_SEARCH_ROM: u8 = 0xF0;
const CMD_READ_REPLY: u8 = 0xBE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchStep {
    Bit,
    Complement,
    Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    Cmd { byte: u8, bits: u8 },
    Search { bit: u8, step: SearchStep },
    ReadReply { bit: u8 },
    Deselected,
}

/// Small test-only 1-Wire target supporting presence pulses, write bytes, read bytes, 8-bit ROM
/// search (`0xF0`), and supply gating (3.0 V on / 2.7 V release, DS18B20 p. 19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TestSlave {
    rom: u8,
    reply: u8,
    powered: bool,
    mode: Mode,
    resets: u32,
    last_reset_ps: u64,
    written: [u8; 8],
    written_len: usize,
    written_bits: u32,
    reads_done: u32,
    releases: u32,
}

impl TestSlave {
    fn with(rom: u8, reply: u8) -> TestSlave {
        TestSlave {
            rom,
            reply,
            powered: false,
            mode: Mode::Idle,
            resets: 0,
            last_reset_ps: 0,
            written: [0; 8],
            written_len: 0,
            written_bits: 0,
            reads_done: 0,
            releases: 0,
        }
    }

    fn written_bytes(&self) -> &[u8] {
        &self.written[..self.written_len]
    }
}

impl State for TestSlave {}

impl Device for TestSlave {
    /// DS18B20 operating minimum `VDD = 3.0 V` (p. 19), 10% release hysteresis (`2.7 V`).
    const MIN_SUPPLY_V: Option<f64> = Some(3.0);
    const RELEASE_SUPPLY_V: Option<f64> = Some(2.7);

    fn new(_params: &Params<'_>) -> Result<TestSlave, Error> {
        Ok(TestSlave::with(0, 0))
    }

    fn run_until(&mut self, _cx: &mut Cx, _limit: Time) -> Option<Stop> {
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn supply_released(&mut self) {
        self.powered = false;
        self.mode = Mode::Idle;
        self.releases += 1;
    }

    fn supply_powered(&mut self, _levels: Levels) {
        self.powered = true;
    }
}

impl OneWireTarget for TestSlave {
    fn reset(&mut self, _cx: &mut Cx, at: Time) -> bool {
        self.resets += 1;
        self.last_reset_ps = at.as_ps();
        if !self.powered {
            self.mode = Mode::Idle;
            return false;
        }
        self.mode = Mode::Cmd { byte: 0, bits: 0 };
        true
    }

    fn next_slot(&self) -> Slot {
        if !self.powered {
            return Slot::Ignore;
        }
        match self.mode {
            Mode::Idle | Mode::Deselected => Slot::Ignore,
            Mode::Cmd { .. } => Slot::Write,
            Mode::Search { bit, step } => {
                let rom_bit = ((self.rom >> bit) & 1) != 0;
                match step {
                    SearchStep::Bit => Slot::Read(rom_bit),
                    SearchStep::Complement => Slot::Read(!rom_bit),
                    SearchStep::Direction => Slot::Write,
                }
            }
            Mode::ReadReply { bit } => Slot::Read(((self.reply >> bit) & 1) != 0),
        }
    }

    fn write_bit(&mut self, _cx: &mut Cx, _at: Time, bit: bool) {
        self.written_bits += 1;
        match self.mode {
            Mode::Cmd { mut byte, mut bits } => {
                if bit {
                    byte |= 1 << bits;
                }
                bits += 1;
                if bits < 8 {
                    self.mode = Mode::Cmd { byte, bits };
                } else {
                    if self.written_len < self.written.len() {
                        self.written[self.written_len] = byte;
                        self.written_len += 1;
                    }
                    self.mode = match byte {
                        CMD_SEARCH_ROM => Mode::Search {
                            bit: 0,
                            step: SearchStep::Bit,
                        },
                        CMD_READ_REPLY => Mode::ReadReply { bit: 0 },
                        _ => Mode::Cmd { byte: 0, bits: 0 },
                    };
                }
            }
            Mode::Search {
                bit: idx,
                step: SearchStep::Direction,
            } => {
                let rom_bit = ((self.rom >> idx) & 1) != 0;
                if bit != rom_bit {
                    self.mode = Mode::Deselected;
                } else if idx + 1 < 8 {
                    self.mode = Mode::Search {
                        bit: idx + 1,
                        step: SearchStep::Bit,
                    };
                } else {
                    self.mode = Mode::Idle;
                }
            }
            _ => {}
        }
    }

    fn read_done(&mut self, _cx: &mut Cx, _at: Time) {
        self.reads_done += 1;
        match self.mode {
            Mode::Search { bit, step } => {
                self.mode = match step {
                    SearchStep::Bit => Mode::Search {
                        bit,
                        step: SearchStep::Complement,
                    },
                    SearchStep::Complement => Mode::Search {
                        bit,
                        step: SearchStep::Direction,
                    },
                    SearchStep::Direction => Mode::Idle,
                };
            }
            Mode::ReadReply { bit } => {
                self.mode = if bit + 1 < 8 {
                    Mode::ReadReply { bit: bit + 1 }
                } else {
                    Mode::Idle
                };
            }
            _ => {}
        }
    }
}

/// Builds a `TestSlave` chip wired to `dq`, `vdd`, and `gnd` with DS18B20 electrical thresholds.
fn slave_chip(netlist: &Netlist, vdd_name: &str, device: TestSlave) -> active::Chip {
    let dq = net(netlist, "dq");
    let vdd = net(netlist, vdd_name);
    let gnd = net(netlist, "gnd");
    let drain = Stage {
        drop: 0.0,
        resistance: DRAIN_OHM,
    };
    let dq_vs_gnd = |volts: f64| Signal {
        terms: vec![(Node::from(dq), 1.0), (Node::from(gnd), -1.0)],
        offset: volts,
    };
    active::Chip {
        part: netlist.parts().next().map(|(id, _)| id),
        outputs: vec![Output {
            pin: dq,
            vcc: vdd,
            gnd,
            high: drain,
            low: drain,
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches: vec![Watch {
            rise: dq_vs_gnd(VIH_V),
            fall: dq_vs_gnd(VIL_V),
            gate: None,
            guaranteed: None,
        }],
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Engine::new(Bus { dq: 0 }), 0))),
    }
}

/// Builds a 5 V 1-Wire circuit with `rpu` (4.7 kohm) and `cbus` (100 pF) on `dq`.
fn onewire_netlist(
    stop_ps: u64,
    max_step_ps: u64,
    extra_nets: &[&str],
    extra_parts: &[String],
) -> Netlist {
    let nets: Vec<String> = ["gnd", "vcc", "dq"]
        .iter()
        .chain(extra_nets)
        .map(|n| format!("{n:?}"))
        .collect();
    let mut parts = vec![
        r#"{ "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
             "voltage": { "value": 5.0, "unit": "V" } }"#
            .to_string(),
        resistor("rpu", "vcc", "dq", PULL_UP_OHM),
        capacitor("cbus", "dq", BUS_CAP_F),
    ];
    parts.extend(extra_parts.iter().cloned());
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop_ps}, "max_step_ps": {max_step_ps}, "grid_ps": {max_step_ps} }} }},
          "ground": "gnd",
          "nets": [{}],
          "parts": [{}]
        }}"#,
        nets.join(", "),
        parts.join(",\n"),
    );
    crate::netlist::parse(json.as_bytes()).unwrap()
}

/// Helper for assembling master `script::chip` schedules on `dq`.
struct MasterScript {
    ops: Vec<(u64, Op)>,
    t: u64,
}

impl MasterScript {
    fn new(start_ps: u64) -> MasterScript {
        MasterScript {
            ops: vec![(0, Op::Drive(Drive::Off))],
            t: start_ps,
        }
    }

    /// Sends a reset pulse of `low_ps` followed by `high_ps` recovery/presence wait.
    /// Returns the release time.
    fn reset(&mut self, low_ps: u64, high_ps: u64) -> u64 {
        self.ops.push((self.t, Op::Drive(Drive::Low)));
        self.t += low_ps;
        let release = self.t;
        self.ops.push((release, Op::Drive(Drive::Off)));
        self.t += high_ps;
        release
    }

    fn write_bit(&mut self, bit: bool) {
        self.ops.push((self.t, Op::Drive(Drive::Low)));
        let (low, slot) = if bit {
            (WRITE_1_LOW, WRITE_1_SLOT)
        } else {
            (WRITE_0_LOW, WRITE_0_SLOT)
        };
        // Drive high after the low phase (matching OneWire::write_bit), then release at slot end.
        self.ops.push((self.t + low, Op::Drive(Drive::High)));
        self.ops.push((self.t + slot - US, Op::Drive(Drive::Off)));
        self.t += slot;
    }

    fn write_byte(&mut self, byte: u8) {
        for i in 0..8 {
            self.write_bit(((byte >> i) & 1) != 0);
        }
    }

    /// Runs one read time slot, returning the falling-edge time `t_fall`.
    fn read_bit(&mut self) -> u64 {
        let fall = self.t;
        self.ops.push((fall, Op::Drive(Drive::Low)));
        self.ops.push((fall + READ_INIT_LOW, Op::Drive(Drive::Off)));
        self.t += READ_SLOT;
        fall
    }

    fn read_byte(&mut self) -> [u64; 8] {
        let mut falls = [0; 8];
        for slot in &mut falls {
            *slot = self.read_bit();
        }
        falls
    }
}

fn slaves(session: &Session) -> Vec<TestSlave> {
    session
        .actives
        .cores()
        .iter()
        .filter_map(|core| match core {
            Core::Device(dev) => dev
                .as_any()
                .downcast_ref::<Native<TestSlave, Engine>>()
                .map(|native| *native.device()),
            _ => None,
        })
        .collect()
}

/// Voltage on `dq` at or immediately before `t_ps` from a step trace.
fn dq_at(trace: &[(u64, f64)], t_ps: u64) -> f64 {
    let idx = trace.partition_point(|&(t, _)| t <= t_ps);
    assert!(idx > 0, "no sample at or before {t_ps} ps");
    trace[idx - 1].1
}

/// Reset threshold and presence pulse timing (DS18B20 Rev 042208, p. 15 Fig. 13, p. 20):
/// - Lows at `tLOW0` max (120 us), just over it (125 us), and just under `RESET_MIN_PS` (299.5 us
///   driven, ~299.77 us on 4.7 kohm / 100 pF) produce no reset and no presence pulse.
/// - Lows just over `RESET_MIN_PS` (300.5 us), stock `OneWire` 2.3.8's 479.25 us driven low, the
///   479.515 us wire low on 4.7 kohm / 100 pF, and a 480 us `tRSTL` low all produce a presence
///   pulse starting `tPDHIGH = 30 us` after release and holding low for `tPDLOW = 120 us`,
///   sampled low at `OneWire::reset`'s 70 us point.
#[test]
fn reset_and_presence_pulse_timing() {
    let mut master = MasterScript::new(20 * US);
    let non_reset_widths = [120 * US, 125 * US, 299_500 * NS];
    let non_reset_rels: Vec<(u64, u64)> = non_reset_widths
        .iter()
        .map(|&w| (w, master.reset(w, 250 * US)))
        .collect();
    let just_over_rel = master.reset(RESET_MIN_PS + 500 * NS, 300 * US);
    let lib_reset_rel = master.reset(479_250 * NS, 300 * US);
    let wire_reset_rel = master.reset(479_515 * NS, 300 * US);
    let reset_rel = master.reset(MASTER_RESET_LOW, 480 * US);
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0x28, 0)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");

    // Non-reset lows (120 us, 125 us, 299.5 us) leave DQ high across the whole presence window.
    for &(width, rel) in &non_reset_rels {
        for offset in [30 * US, 70 * US, 120 * US, 200 * US] {
            assert!(
                dq_at(&dq, rel + offset) > 4.5,
                "short {width} ps pulse must not elicit presence at +{offset} ps"
            );
        }
    }

    // Just over threshold (300.5 us), OneWire 2.3.8's 479.25 us driven low, and the 479.515 us
    // wire low all elicit a presence pulse low at the 70 us sample point and released afterwards.
    let expected_low = 5.0 * DRAIN_OHM / (PULL_UP_OHM + DRAIN_OHM);
    for (label, rel) in [
        ("300.5 us (just over threshold)", just_over_rel),
        ("479.25 us (OneWire 2.3.8 driven)", lib_reset_rel),
        ("479.515 us (OneWire 2.3.8 on wire)", wire_reset_rel),
    ] {
        let v = dq_at(&dq, rel + 70 * US);
        assert!(
            (v - expected_low).abs() < 0.05,
            "{label}: presence pulse at +70 us got {v} V, expected ~{expected_low} V"
        );
        assert!(
            dq_at(&dq, rel + PRESENCE_DELAY_PS + PRESENCE_LOW_PS + 10 * US) > 4.5,
            "{label}: DQ should return high after tPDLOW"
        );
    }

    // After the 480 us reset pulse:
    // - Still high during tPDHIGH (15-60 us, model 30 us) once RC rise settles.
    assert!(
        dq_at(&dq, reset_rel + 15 * US) > 4.5,
        "DQ should be high during tPDHIGH"
    );
    assert!(
        dq_at(&dq, reset_rel + PRESENCE_DELAY_PS - US) > 4.5,
        "DQ should stay high until tPDHIGH (30 us)"
    );
    // - Pulled low by slave open drain across tPDLOW (60-240 us, model 120 us).
    for offset in [
        PRESENCE_DELAY_PS + 5 * US,
        70 * US, // OneWire::reset() sample point
        PRESENCE_DELAY_PS + PRESENCE_LOW_PS - 2 * US,
    ] {
        let v = dq_at(&dq, reset_rel + offset);
        assert!(
            (v - expected_low).abs() < 0.05,
            "presence pulse at +{offset} ps: got {v} V, expected ~{expected_low} V"
        );
    }
    // - Released after tPDHIGH + tPDLOW (150 us) and back near 5 V well before tRSTH (480 us).
    assert!(
        dq_at(
            &dq,
            reset_rel + PRESENCE_DELAY_PS + PRESENCE_LOW_PS + 10 * US
        ) > 4.5,
        "DQ should return high after tPDLOW (120 us)"
    );

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(slave.resets, 4);
    assert!(
        slave.last_reset_ps >= reset_rel && slave.last_reset_ps < reset_rel + 2 * US,
        "reset landed on the rising edge after release"
    );
}

/// Write-0 at the datasheet maximum (`tLOW0 = 120 us`, p. 20) and just over it (`125 us`) still
/// decode as `0` bits rather than resets, and a write-slot low just under `RESET_MIN_PS`
/// (`299.5 us`) still decodes as `0` while one just over (`300.5 us`) fires a reset without
/// injecting a bogus `0` bit.
#[test]
fn longest_write_zero_and_threshold_edges_during_write() {
    let mut master = MasterScript::new(20 * US);
    master.reset(MASTER_RESET_LOW, 300 * US);
    // Write 0b1010_0101 using custom low widths for the zero bits:
    // bit 0: 1 (10 us)
    // bit 1: 0 at tLOW0 max (120 us)
    // bit 2: 1 (10 us)
    // bit 3: 0 just over tLOW0 max (125 us)
    // bit 4: 0 just under RESET_MIN_PS (299.5 us driven -> ~299.77 us on wire)
    // bit 5: 1 (10 us)
    // bit 6: 0 at nominal 65 us
    // bit 7: 1 (10 us)
    let custom_low = |m: &mut MasterScript, low_ps: u64| {
        m.ops.push((m.t, Op::Drive(Drive::Low)));
        m.ops.push((m.t + low_ps, Op::Drive(Drive::Off)));
        m.t += low_ps + 15 * US;
    };
    master.write_bit(true);
    custom_low(&mut master, 120 * US);
    master.write_bit(true);
    custom_low(&mut master, 125 * US);
    custom_low(&mut master, 299_500 * NS);
    master.write_bit(true);
    master.write_bit(false);
    master.write_bit(true);
    // Now expecting another Write slot: send a low just over RESET_MIN_PS (300.5 us) -> reset.
    let threshold_reset = master.reset(RESET_MIN_PS + 500 * NS, 300 * US);
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, 0)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");
    assert!(
        dq_at(&dq, threshold_reset + 70 * US) < VIL_V,
        "300.5 us low during Write slot must elicit a presence pulse"
    );

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(slave.resets, 2);
    assert_eq!(slave.written_bytes(), &[0b1010_0101]);
    assert_eq!(slave.written_bits, 8);
}

/// Write-0 (`tLOW0 = 65 us`) and Write-1 (`tLOW1 = 10 us`) slots deliver exact LSB-first bytes,
/// and a 480 us reset arriving during a Write slot does not inject a bogus 0 bit
/// (DS18B20 Rev 042208, p. 16 Fig. 14, p. 20).
#[test]
fn write_zero_and_write_one_slots() {
    let mut master = MasterScript::new(20 * US);
    master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(0xC5); // 0b1100_0101: mixes 0s, 1s, consecutive 0s and 1s
    master.write_byte(0x3A); // 0b0011_1010
    // Now device expects Slot::Write; send a 480 us reset instead of a bit.
    let second_reset = master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(0x96);
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, 0)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");
    assert!(
        dq_at(&dq, second_reset + 70 * US) < VIL_V,
        "second reset during Write slot must produce a presence pulse"
    );

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(slave.resets, 2);
    assert_eq!(slave.written_bytes(), &[0xC5, 0x3A, 0x96]);
    assert_eq!(
        slave.written_bits, 24,
        "reset must not inject a bogus 0 bit"
    );
}

/// Read slots (DS18B20 Rev 042208, p. 16 Fig. 14, p. 17, 20):
/// On read-0, the slave pulls DQ low at 100 ns — before the master releases at 2 us — so DQ never
/// glitches high, stays low past the 15 us `tRDV` sample point, and releases at 30 us before the
/// 60 us `tSLOT` ends. On read-1, DQ rises immediately after the master releases at 2 us.
#[test]
fn read_slots_pull_low_before_master_release_and_hold_past_15_us() {
    let want: u8 = 0xA5; // 0b1010_0101
    let mut master = MasterScript::new(20 * US);
    master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(CMD_READ_REPLY);
    let falls = master.read_byte();
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, want)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");

    let mut sampled_13us = 0u8;
    let mut sampled_15us = 0u8;
    for (bit_idx, &fall) in falls.iter().enumerate() {
        let expected_bit = ((want >> bit_idx) & 1) != 0;
        let v_13 = dq_at(&dq, fall + READ_SAMPLE_OFFSET);
        let v_15 = dq_at(&dq, fall + 15 * US);
        if v_13 > VIH_V {
            sampled_13us |= 1 << bit_idx;
        }
        if v_15 > VIH_V {
            sampled_15us |= 1 << bit_idx;
        }

        if !expected_bit {
            // Every step from master release (2 us) through 28 us must stay strictly below VIL:
            // no upward glitch when the master releases DQ.
            let mut checked = 0;
            for &(t, v) in dq
                .iter()
                .filter(|&&(t, _)| t >= fall + READ_INIT_LOW && t <= fall + READ_HOLD_PS - 2 * US)
            {
                assert!(
                    v < VIL_V,
                    "bit {bit_idx} (read-0) glitched to {v} V at +{} ns",
                    (t - fall) / NS
                );
                checked += 1;
            }
            assert!(checked >= 5, "bit {bit_idx} checked {checked} points");
            assert!(
                v_15 < 0.4,
                "bit {bit_idx} (read-0) must stay low past 15 us tRDV: got {v_15} V"
            );
            assert!(
                dq_at(&dq, fall + READ_HOLD_PS + 10 * US) > 4.5,
                "bit {bit_idx} (read-0) must release and rise before tSLOT (60 us)"
            );
        } else {
            assert!(
                v_13 > 4.5 && v_15 > 4.5,
                "bit {bit_idx} (read-1) should be high at 13 us ({v_13} V) and 15 us ({v_15} V)"
            );
        }
    }
    assert_eq!(sampled_13us, want);
    assert_eq!(sampled_15us, want);

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(slave.reads_done, 8);
}

/// Two devices on one shared `DQ` wire perform Search ROM (`0xF0`, DS18B20 Rev 042208, p. 11,
/// p. 13 Fig. 11):
/// - Both answer presence on reset.
/// - Wired-AND combines bit and complement slots across all four combinations `(0,0)`, `(0,1)`,
///   `(1,0)`, `(1,1)`.
/// - The device whose bit is `1` sees the other device hold `DQ` low for 30 us during read slots
///   and treats it as a completed read slot (never as a write-0 or reset).
/// - Two passes selecting opposite branches at the conflict discover both ROMs cleanly.
#[test]
fn two_devices_wired_and_rom_search() {
    // Bit 0: (1,1), Bit 1: (1,0) [conflict], Bit 2: (0,1), Bit 3: (0,0),
    // Bit 4: (1,0), Bit 5: (0,1), Bit 6: (1,1), Bit 7: (0,0).
    let rom_a: u8 = 0b0101_0011;
    let rom_b: u8 = 0b0110_0101;

    // Schedule two complete Search ROM passes:
    // Pass 1 picks `1` at the first conflict (selects rom_a, deselects rom_b).
    // Pass 2 picks `0` at the first conflict (selects rom_b, deselects rom_a).
    let mut master = MasterScript::new(20 * US);
    let mut pass_slots = [[(0u64, 0u64); 8]; 2];
    for (pass, &target_rom) in [rom_a, rom_b].iter().enumerate() {
        master.reset(MASTER_RESET_LOW, 300 * US);
        master.write_byte(CMD_SEARCH_ROM);
        for (bit, slot) in pass_slots[pass].iter_mut().enumerate() {
            let b_fall = master.read_bit();
            let c_fall = master.read_bit();
            *slot = (b_fall, c_fall);
            let dir = ((target_rom >> bit) & 1) != 0;
            master.write_bit(dir);
        }
    }
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(rom_a, 0)),
            slave_chip(&netlist, "vcc", TestSlave::with(rom_b, 0)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");

    for (pass, &expected_rom) in [rom_a, rom_b].iter().enumerate() {
        let mut discovered = 0u8;
        for (bit, &(b_fall, c_fall)) in pass_slots[pass].iter().enumerate() {
            let b = dq_at(&dq, b_fall + READ_SAMPLE_OFFSET) > VIH_V;
            let c = dq_at(&dq, c_fall + READ_SAMPLE_OFFSET) > VIH_V;
            if bit == 0 {
                // Both have 1: bit=1, complement=0.
                assert_eq!((b, c), (true, false), "pass {pass} bit 0");
                discovered |= 1;
            } else if bit == 1 {
                // Conflict: rom_a has 1, rom_b has 0 -> wired-AND gives (0, 0)!
                assert_eq!(
                    (b, c),
                    (false, false),
                    "pass {pass} bit 1 must show conflict"
                );
                if ((expected_rom >> bit) & 1) != 0 {
                    discovered |= 1 << bit;
                }
            } else {
                // Only one device remains selected -> complement must be exact inverse of bit.
                assert_ne!(b, c, "pass {pass} bit {bit} should have no conflict");
                if b {
                    discovered |= 1 << bit;
                }
            }
        }
        assert_eq!(discovered, expected_rom, "pass {pass}");
    }

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [a, b] = slaves(&session).try_into().unwrap();
    assert_eq!(a.resets, 2);
    assert_eq!(b.resets, 2);
    assert_eq!(a.written_bytes(), &[CMD_SEARCH_ROM, CMD_SEARCH_ROM]);
    assert_eq!(b.written_bytes(), &[CMD_SEARCH_ROM, CMD_SEARCH_ROM]);
    // Each device completed all 8 bit+complement pairs (16 reads) on its winning pass, and 2 bit+
    // complement pairs (4 reads) up to the bit-1 conflict on its losing pass = 20 reads total.
    assert_eq!(a.reads_done, 20);
    assert_eq!(b.reads_done, 20);
}

/// A reset arriving in the middle of a read-0:
/// 1. Master starts a read-0 (releases at 2 us while slave holds DQ low), then pulls DQ low again
///    at +10 us (mid read-0 hold) and holds for 480 us (`tRSTL`, DS18B20 p. 15, 20).
/// 2. Master starts a 480 us low directly while the slave is armed for read-0.
///
/// In both cases, the slave releases its read-0 hold at 30 us, sees DQ stay low until >= 480 us,
/// fires Reset (NOT `read_done`), sends a presence pulse, and handles the next command cleanly.
#[test]
fn reset_in_the_middle_of_a_read_zero() {
    let mut master = MasterScript::new(20 * US);
    // Setup 1: enter ReadReply with bit 0 = 0 (reply = 0x00).
    master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(CMD_READ_REPLY);
    // Variant A: start read slot (2 us low), release, then pull low at +10 us for a 480 us reset.
    let read_start = master.t;
    master.ops.push((read_start, Op::Drive(Drive::Low)));
    master
        .ops
        .push((read_start + READ_INIT_LOW, Op::Drive(Drive::Off)));
    master
        .ops
        .push((read_start + 10 * US, Op::Drive(Drive::Low)));
    let rel_a = read_start + 10 * US + MASTER_RESET_LOW;
    master.ops.push((rel_a, Op::Drive(Drive::Off)));
    master.t = rel_a + 300 * US;

    // Setup 2: write CMD_READ_REPLY again, then send a continuous 480 us reset immediately.
    master.write_byte(CMD_READ_REPLY);
    let rel_b = master.reset(MASTER_RESET_LOW, 300 * US);

    // Follow-up command after recovery proves the bus is back in normal state.
    master.write_byte(0x5A);
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, 0x00)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");

    // Both aborted read-0 resets must produce clean presence pulses at +70 us.
    assert!(
        dq_at(&dq, rel_a + 70 * US) < VIL_V,
        "mid-read-0 reset (variant A) must elicit a presence pulse"
    );
    assert!(
        dq_at(&dq, rel_b + 70 * US) < VIL_V,
        "direct reset during read-0 (variant B) must elicit a presence pulse"
    );

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(slave.resets, 3);
    assert_eq!(
        slave.reads_done, 0,
        "neither aborted read-0 may call read_done"
    );
    assert_eq!(
        slave.written_bytes(),
        &[CMD_READ_REPLY, CMD_READ_REPLY, 0x5A]
    );
}

/// When the device's supply drops below `RELEASE_SUPPLY_V` (2.7 V) mid-read-0, `supply_released`
/// immediately releases `DQ` (no lag to 30 us), aborts the slot without calling `read_done`,
/// refuses presence pulses while unpowered, and recovers cleanly once `VDD` returns to 5 V.
#[test]
fn supply_released_mid_transfer() {
    let mut master = MasterScript::new(20 * US);
    master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(CMD_READ_REPLY);
    // Start a read-0 slot; VDD will drop at +10 us (well before the 30 us read-0 release).
    let read_fall = master.read_bit();
    let drop_at = read_fall + 10 * US;
    // While unpowered, send a reset pulse: slave must not answer with a presence pulse.
    master.t = read_fall + 100 * US;
    let unpowered_rel = master.reset(MASTER_RESET_LOW, 300 * US);
    // Power returns before the next reset.
    let restore_at = master.t;
    master.t += 50 * US;
    let recovered_rel = master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(0x42);
    let stop = master.t + 50 * US;

    // Separate stepped `vdd` powers the slave while `vcc` (5 V) feeds the bus pull-up `rpu`.
    let vdd_source = format!(
        r#"{{ "name": "vdd_src", "kind": "voltage_source", "pins": {{ "p": "vdd", "n": "gnd" }},
             "voltage": {{ "kind": "steps",
               "initial": {{ "value": 5.0, "unit": "V" }},
               "events": [
                 {{ "t_ps": {drop_at}, "level": {{ "value": 0.0, "unit": "V" }} }},
                 {{ "t_ps": {restore_at}, "level": {{ "value": 5.0, "unit": "V" }} }}
               ] }} }}"#
    );
    let netlist = onewire_netlist(stop, US, &["vdd"], &[vdd_source]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vdd", TestSlave::with(0, 0x00)),
        ]
    };

    let (trace, diagnostics) = run_active(&netlist, chips());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let dq = volts(&trace, "dq");

    // Before supply drop (5 us into read-0), slave is holding DQ low.
    assert!(
        dq_at(&dq, read_fall + 5 * US) < VIL_V,
        "slave holds DQ low before supply drops"
    );
    // Right after supply drops at 10 us (still 15 us before normal 30 us release), DQ rises high!
    assert!(
        dq_at(&dq, drop_at + 5 * US) > 4.5,
        "supply release must drop DQ drive immediately, not wait until 30 us"
    );
    // While unpowered, reset gets no presence pulse.
    assert!(
        dq_at(&dq, unpowered_rel + 70 * US) > 4.5,
        "unpowered device must not drive a presence pulse"
    );
    // After power returns, reset gets a normal presence pulse.
    assert!(
        dq_at(&dq, recovered_rel + 70 * US) < VIL_V,
        "repowered device must answer reset with presence pulse"
    );

    let mut session = open(&netlist, chips(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    let [slave] = slaves(&session).try_into().unwrap();
    assert_eq!(
        slave.resets, 3,
        "reset is still delivered while unpowered so a device can flag parasite power"
    );
    assert_eq!(slave.releases, 1);
    assert_eq!(
        slave.reads_done, 0,
        "aborted read-0 must not call read_done"
    );
    assert_eq!(slave.written_bytes(), &[CMD_READ_REPLY, 0x42]);
}

/// Splitting a session into arbitrary chunks, running at different `max_step_ps` step sizes, and
/// rewinding a session mid-transfer via `Session::apply` all produce identical results.
#[test]
fn split_step_sizes_and_rewind_give_identical_results() {
    let want: u8 = 0x6D; // 0b0110_1101
    let mut master = MasterScript::new(20 * US);
    let reset_rel = master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(CMD_READ_REPLY);
    let read_falls = master.read_byte();
    let stop = master.t + 50 * US;

    // 1. Different step sizes (250 ns, 1 us, 5 us) produce the exact same sampled bits and device
    //    state.
    for max_step in [250 * NS, US, 5 * US] {
        let netlist = onewire_netlist(stop, max_step, &[], &[]);
        let chips = || {
            vec![
                scripted(&netlist, "dq", "dq", &master.ops, None),
                slave_chip(&netlist, "vcc", TestSlave::with(0, want)),
            ]
        };
        let (trace, diagnostics) = run_active(&netlist, chips());
        assert!(diagnostics.is_empty(), "step {max_step}: {diagnostics:?}");
        let dq = volts(&trace, "dq");
        assert!(dq_at(&dq, reset_rel + 70 * US) < VIL_V);
        let mut sampled = 0u8;
        for (bit_idx, &fall) in read_falls.iter().enumerate() {
            if dq_at(&dq, fall + READ_SAMPLE_OFFSET) > VIH_V {
                sampled |= 1 << bit_idx;
            }
        }
        assert_eq!(sampled, want, "max_step {max_step} ps");

        let mut session = open(&netlist, chips(), BUDGET);
        session.advance_to(Time::from_ps(stop));
        let [slave] = slaves(&session).try_into().unwrap();
        assert_eq!(slave.resets, 1);
        assert_eq!(slave.written_bytes(), &[CMD_READ_REPLY]);
        assert_eq!(slave.reads_done, 8);
    }

    // 2. Chunked `advance_to` (splitting around every landing, 1 ps either side, and random
    //    offsets) matches a single batch run byte-for-byte.
    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, want)),
        ]
    };
    let mut batch = open(&netlist, chips(), BUDGET);
    batch.advance_to(Time::from_ps(stop));
    let batch_slave = slaves(&batch);
    let batch_results = finish(batch);

    let mut chunked = open(&netlist, chips(), BUDGET);
    let mut rng = Rng(0x1010_cafe);
    let t = transient(&netlist);
    while let SessionState::Running { now, next, .. } = &chunked.state {
        let (now, landing) = (now.as_ps(), next.at.as_ps());
        let to = match rng.below(5) {
            0 => landing,
            1 => landing - 1,
            2 => landing + 1,
            3 => t.next_row_after(Time::from_ps(now)).as_ps(),
            _ => now + 1 + rng.below(40 * US),
        };
        chunked.advance_to(Time::from_ps(to));
    }
    assert_eq!(slaves(&chunked), batch_slave);
    assert_same_folder(b"{}", &netlist, &finish(chunked), &batch_results);

    // 3. Real rewind via `Session::apply`: advance into the middle of read-0 (bit 1 of 0x6D),
    //    stop strictly inside an in-flight step so `ahead` has already stepped past `toggle_at`,
    //    then close `sw1` via `apply` to force `Actives` to rewind `Native<TestSlave, Engine>` to
    //    `committed` and replay. Must match the batch run with `sw1` statically scheduled there,
    //    byte-for-byte.
    let switch_live = r#"{ "name": "sw1", "kind": "switch", "pins": { "a": "vcc", "b": "load" },
              "on_resistance": { "value": 100.0, "unit": "ohm" },
              "off_resistance": { "value": 1e9, "unit": "ohm" },
              "initial": "open",
              "events": [],
              "bounce": null }"#
        .to_string();
    let load_r = resistor("rload", "load", "gnd", 1_000.0);
    let netlist_live = onewire_netlist(stop, 5 * US, &["load"], &[switch_live, load_r.clone()]);
    let make_chips = |nl: &Netlist| {
        vec![
            scripted(nl, "dq", "dq", &master.ops, None),
            slave_chip(nl, "vcc", TestSlave::with(0, want)),
        ]
    };

    let mut live_session = open(&netlist_live, make_chips(&netlist_live), BUDGET);
    // Advance into the read-0 hold of bit 1 (want = 0b0110_1101) where the step spans several us.
    live_session.advance_to(Time::from_ps(read_falls[1] + 15 * US));
    let toggle_at = match &live_session.state {
        SessionState::Running { now, next, .. } => {
            assert!(next.at.as_ps() > now.as_ps() + 1);
            (now.as_ps() + next.at.as_ps()) / 2
        }
        _ => panic!("expected running session mid-read-0"),
    };
    live_session.advance_to(Time::from_ps(toggle_at));
    assert!(
        matches!(
            &live_session.state,
            SessionState::Running {
                accepted,
                now,
                next
            } if accepted.at < *now && *now < next.at
        ),
        "must stop mid-step so apply forces a real rewind"
    );
    let applied = live_session
        .apply(&Input {
            part: Name::new("sw1").unwrap(),
            at: Time::from_ps(toggle_at),
            setting: Setting::Contact(Contact::Closed),
        })
        .unwrap();
    assert_eq!(applied.at, Time::from_ps(toggle_at));
    live_session.advance_to(Time::from_ps(stop));

    let switch_static = format!(
        r#"{{ "name": "sw1", "kind": "switch", "pins": {{ "a": "vcc", "b": "load" }},
              "on_resistance": {{ "value": 100.0, "unit": "ohm" }},
              "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
              "initial": "open",
              "events": [{{ "t_ps": {toggle_at}, "state": "closed" }}],
              "bounce": null }}"#
    );
    let netlist_static = onewire_netlist(stop, 5 * US, &["load"], &[switch_static, load_r]);
    let mut static_session = open(&netlist_static, make_chips(&netlist_static), BUDGET);
    static_session.advance_to(Time::from_ps(stop));
    let static_slave = slaves(&static_session);
    let static_results = finish(static_session);

    assert_eq!(slaves(&live_session), static_slave);
    assert_same_folder(
        b"{}",
        &netlist_static,
        &finish(live_session),
        &static_results,
    );
}

/// Direct `Core` checkpoint (`clone` / `clone_from`) rewind mid-presence and mid-read-0 yields
/// the exact same wire trace and device state as a straight run.
#[test]
fn core_checkpoint_rewind_matches_straight_run() {
    let want: u8 = 0x55;
    let mut master = MasterScript::new(20 * US);
    master.reset(MASTER_RESET_LOW, 300 * US);
    master.write_byte(CMD_READ_REPLY);
    let falls = master.read_byte();
    let stop = master.t + 50 * US;

    let netlist = onewire_netlist(stop, US, &[], &[]);
    let chips = || {
        vec![
            scripted(&netlist, "dq", "dq", &master.ops, None),
            slave_chip(&netlist, "vcc", TestSlave::with(0, want)),
        ]
    };

    // Straight run.
    let mut straight = open(&netlist, chips(), BUDGET);
    straight.advance_to(Time::from_ps(stop));
    let want_slave = slaves(&straight);
    let straight_results = finish(straight);

    // Split right before read-0 drive (at +50 ns), right inside read-0 hold (+15 us), and at
    // release (+30 us) across every bit slot.
    let mut split = open(&netlist, chips(), BUDGET);
    for &fall in &falls {
        split.advance_to(Time::from_ps(fall + 50 * NS));
        split.advance_to(Time::from_ps(fall + 15 * US));
        split.advance_to(Time::from_ps(fall + READ_HOLD_PS));
    }
    split.advance_to(Time::from_ps(stop));
    assert_eq!(slaves(&split), want_slave);
    assert_same_folder(b"{}", &netlist, &finish(split), &straight_results);
}
