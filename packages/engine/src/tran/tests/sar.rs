//! The ESP32-S3's SAR ADC through the engine. A program makes one ADC1 read of GPIO6 the way
//! IDF's `adc_oneshot_read` does, each op as `Program` in `orbe-espressif`'s tests encodes it.
//! GPIO16 rises just before the start's store, and GPIO21 or GPIO15 rises once the code lands,
//! as its bit 11 is set or clear.

use std::sync::Arc;

use super::active::{NS, US, run_active};
use super::spi::Program;
use crate::blob::Blobs;
use crate::logic::Level;
use crate::name::Ref;
use crate::netlist::Netlist;
use crate::trace::Trace;

const GPIO: u32 = 0x6000_4000;
const ANALOG: u32 = 0x6000_e000;
const SENS: u32 = 0x6000_8000 + 0x800;
const MEAS1_CTRL2: u32 = SENS + 0x0c;
/// `SAR1_EN_PAD_FORCE`, channel 5's `SAR1_EN_PAD` bit and `MEAS1_START_FORCE`.
const CTRL2: u32 = 1 << 31 | 1 << (19 + 5) | 1 << 18;
const START: u32 = 1 << 17;
const MARK: u32 = 1 << 16;
const HIGH: u32 = 1 << 21;
const LOW: u32 = 1 << 15;
const LOOP: [u8; 3] = [0x06, 0xff, 0xff];

/// A write of `byte` to register `reg` of the SAR ADC's analog I2C block.
fn regi2c(reg: u32, byte: u32) -> (u32, u32) {
    (ANALOG + 4, 0x69 | reg << 8 | byte << 16 | 1 << 24)
}

/// IDF's writes for a read of ADC1 channel 5 at 11 dB on the default eFuse set, ending in the
/// start.
fn setup() -> [(u32, u32); 8] {
    [
        (SENS + 0x104, 1 << 30),
        (SENS + 0x3c, 3 << 29),
        (SENS, 0x2004_0001),
        (MEAS1_CTRL2, CTRL2),
        regi2c(2, 4 << 4),
        regi2c(1, 2010 >> 8),
        regi2c(0, 2010 & 0xff),
        (MEAS1_CTRL2, CTRL2 | START),
    ]
}

/// GPIO15, GPIO16 and GPIO21 out. [`setup`], with GPIO16 raised before the start's store. Then
/// `nops` NOPs, the poll of `MEAS1_DONE_SAR`, and GPIO21 raised if the code's bit 11 is set,
/// else GPIO15.
fn one_read(nops: usize) -> Program {
    let pairs = setup();
    let mut literals: Vec<u32> = pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
    let more = literals.len();
    literals.extend([GPIO, MARK | HIGH | LOW, MARK, HIGH, LOW]);
    let mut program = Program::new(literals);
    // `GPIO_ENABLE_W1TS` for the three pads.
    program.l32r(5, more).l32r(6, more + 1).s32i(6, 5, 0x24);
    for k in 0..pairs.len() {
        if k == pairs.len() - 1 {
            // `GPIO_OUT_W1TS`.
            program.l32r(6, more + 2).s32i(6, 5, 0x08);
        }
        program.l32r(2, 2 * k).l32r(3, 2 * k + 1).s32i(3, 2, 0);
    }
    // `nop`, 3 bytes, so four of them keep the poll's alignment.
    for _ in 0..nops {
        program.raw(&[0xf0, 0x20, 0x00]);
    }
    let poll = program.pc();
    program.l32i(3, 2, 0);
    // `bbci a3, 16, poll`: op0 7, r 7 for a bit at 16 or above, s a3, t bit 16's low four bits.
    let imm = poll.wrapping_sub(program.pc() + 4) as u8;
    program.raw(&[0x07, 0x70 | 3, imm]);
    // `bbci a3, 11` over the 9 bytes that raise GPIO21 and loop: r 6 below bit 16, t 11.
    program.raw(&[11 << 4 | 7, 0x60 | 3, 12 - 4]);
    program.l32r(6, more + 3).s32i(6, 5, 0x08).raw(&LOOP);
    program.l32r(6, more + 4).s32i(6, 5, 0x08).raw(&LOOP);
    program
}

/// A 3.3 V ESP32-S3 running [`one_read`] for 40 us, with GPIO6 on a source that steps from
/// 0.5 V to 2.5 V at `step_ps`.
fn run(step_ps: u64, nops: usize) -> Trace {
    let elf = one_read(nops).elf();
    let mut blobs = Blobs::new();
    let bytes = elf.len();
    let sha256 = blobs.add(Arc::from(elf));
    let ohm = |value: f64| format!(r#"{{ "value": {value:?}, "unit": "ohm" }}"#);
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {US}, "grid_ps": {US} }} }},
          "ground": "gnd",
          "nets": ["gnd", "vdd", "adc", "mark", "high", "low"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vdd", "n": "gnd" }},
              "voltage": {{ "value": 3.3, "unit": "V" }} }},
            {{ "name": "va", "kind": "voltage_source", "pins": {{ "p": "adc", "n": "gnd" }},
              "voltage": {{ "kind": "step", "initial": {{ "value": 0.5, "unit": "V" }},
                           "final": {{ "value": 2.5, "unit": "V" }}, "at_ps": {step_ps} }} }},
            {{ "name": "u1", "kind": "esp32s3",
              "pins": {{ "VCC": "vdd", "GND": "gnd", "GPIO6": "adc", "GPIO16": "mark",
                        "GPIO21": "high", "GPIO15": "low" }},
              "firmware": {{ "elf": {{ "sha256": "{sha256}", "bytes": {bytes} }} }},
              "output": {{ "high_drop": {{ "value": 0.0, "unit": "V" }}, "high_resistance": {r},
                          "low_drop": {{ "value": 0.0, "unit": "V" }}, "low_resistance": {r} }},
              "pull_up_resistance": {pull},
              "leakage_resistance": {leak},
              "input_threshold": {{ "low": {{ "value": 0.25, "unit": "1" }},
                                   "high": {{ "value": 0.75, "unit": "1" }} }} }}
          ]
        }}"#,
        stop = 40 * US,
        r = ohm(17.0),
        pull = ohm(45e3),
        leak = ohm(66e6),
    );
    let netlist: Netlist = crate::netlist::parse_with(json.as_bytes(), &blobs).unwrap();
    let (trace, diagnostics) = run_active(&netlist, Vec::new());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    trace
}

/// The picosecond `pin` first reads high, if it does.
fn rises(trace: &Trace, pin: &str) -> Option<u64> {
    let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    logic
        .changes()
        .iter()
        .find(|change| change.signal == index && change.level == Level::High)
        .map(|change| change.at.as_ps())
}

/// Whether the read saw 2.5 V, and when its code landed.
fn read(step_ps: u64, nops: usize) -> (bool, u64) {
    let trace = run(step_ps, nops);
    match (rises(&trace, "GPIO21"), rises(&trace, "GPIO15")) {
        (Some(at), None) => (true, at),
        (None, Some(at)) => (false, at),
        either => panic!("one result pin rises: {either:?}"),
    }
}

/// The conversion holds the pad's voltage at the start's store, and the code lands 559 SAR
/// cycles later: 27.95 us of RTC_FAST_CLK at 20 MHz on a bare chip. A step a picosecond after the
/// sample point is not in the code, though the code is not out until long after.
#[test]
fn an_adc1_read_samples_the_pad_at_its_start_and_lands_the_code_559_sar_cycles_later() {
    let still = run(40 * US, 0);
    let mark = rises(&still, "GPIO16").expect("GPIO16 rises before the start");
    let (high, landed) = read(40 * US, 0);
    assert!(!high);
    let (mut early, mut late) = (1, landed);
    assert!(read(early, 0).0);
    while late - early > 1 {
        let mid = early + (late - early) / 2;
        if read(mid, 0).0 {
            early = mid;
        } else {
            late = mid;
        }
    }
    let sample = early;
    assert!(
        sample > mark && sample - mark < 100 * NS,
        "the pad is sampled {} ps after GPIO16 rises",
        sample - mark
    );
    // The poll loop takes 125 ns, so a run sees the code up to 125 ns after it is done. Four
    // NOPs keep the loop's alignment and move it 100 ns, so 0 to 16 of them in fours try each
    // 25 ns CPU cycle of it, and the earliest landing is within a cycle of the code being done:
    // 559 SAR cycles, 27.95 us, then about 150 ns for the poll's read, the branch and the store.
    let earliest = [4, 8, 12, 16]
        .into_iter()
        .map(|nops| read(40 * US, nops).1)
        .fold(landed, u64::min);
    assert!(
        (28_075 * NS..28_125 * NS).contains(&(earliest - sample)),
        "the code lands {} ps after the sample",
        earliest - sample
    );
    let (after, at) = read(sample + 1, 0);
    assert!(!after);
    assert_eq!(at, landed, "the step moves no time");
}
