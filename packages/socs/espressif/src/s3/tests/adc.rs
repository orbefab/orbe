//! A one-shot conversion as IDF's `adc_oneshot_read` runs it, through the whole chip: the
//! sample halt at the start's store, the code in `MEAS1_DATA_SAR` 25 SAR cycles later, and the
//! same halts however the run splits.

use super::super::curve::Curve;
use super::*;

const ANALOG: u32 = 0x6000_e000;
const SENS: u32 = RTC_CNTL + 0x800;
const MEAS1_CTRL2: u32 = SENS + 0x0c;
/// `SAR1_EN_PAD_FORCE`, channel 5's `SAR1_EN_PAD` bit and `MEAS1_START_FORCE`.
const CTRL2: u32 = 1 << 31 | 1 << (19 + 5) | 1 << 18;
const START: u32 = 1 << 17;
const DATA: u32 = 0x3fcb_0000;
const GPIO6_VOLTS: f64 = 1.65;

/// A write of `byte` to register `reg` of the SAR ADC's analog I2C block.
fn regi2c(reg: u32, byte: u32) -> (u32, u32) {
    (ANALOG + 4, 0x69 | reg << 8 | byte << 16 | 1 << 24)
}

/// IDF's writes for a read of ADC1 channel 5 at 11 dB on the synthetic set, ending in `start`.
fn setup(start: u32) -> Vec<(u32, u32)> {
    vec![
        (SENS + 0x104, 1 << 30),
        (SENS + 0x3c, 3 << 29),
        (SENS, 0x2004_0001),
        (MEAS1_CTRL2, CTRL2),
        regi2c(2, 4 << 4),
        regi2c(1, 2010 >> 8),
        regi2c(0, 2010 & 0xff),
        (MEAS1_CTRL2, start),
    ]
}

/// [`setup`], then the poll of `MEAS1_DONE_SAR`, the word stored at `DATA`, and GPIO21 raised.
fn conversion() -> Program {
    let pairs = setup(CTRL2 | START);
    let mut literals: Vec<u32> = pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
    let more = literals.len();
    literals.extend([MEAS1_CTRL2, DATA, GPIO, 1 << 21]);
    let mut program = Program::new(&literals);
    for k in 0..pairs.len() {
        program.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
    }
    program.l32r(2, more);
    let poll = program.pc();
    program.rri8(2, 3, 2, 0);
    // `bbci a3, 16, poll`: op0 7, r 7 for a bit at 16 or above, s a3, t bit 16's low four bits.
    let imm = poll.wrapping_sub(program.pc() + 4) as u8;
    program.raw(&[0x07, 0x70 | 3, imm]);
    program
        .l32r(4, more + 1)
        .rri8(6, 3, 4, 0)
        .l32r(5, more + 2)
        .l32r(6, more + 3)
        .rri8(6, 6, 5, 0x24)
        .rri8(6, 6, 5, 0x08)
        .raw(&LOOP);
    program
}

/// Each halt with GPIO21's drive after it, through crystal cycle `through` in limits `step`
/// apart, with GPIO6 at 1.65 V at every sample.
fn run(step: u64) -> (Vec<(Halt, PadDrive)>, Esp32s3) {
    let mut chip = conversion().chip_on(&[6, 21]);
    let mut seen = Vec::new();
    let mut limit = 0;
    while limit < 600 {
        limit = (limit + step).min(600);
        while let Some(halt) = chip.run_until(c(limit)) {
            if let Halt::Change { sample: true, .. } = halt {
                chip.sample(|gpio| if gpio == 6 { GPIO6_VOLTS } else { 0.0 });
            }
            seen.push((halt, chip.drive(21)));
        }
    }
    (seen, chip)
}

/// The start's store halts with `sample` at its own tick, and the core reads the code 25 SAR
/// cycles later, at the same ticks however the run splits.
#[test]
fn a_conversion_samples_at_its_start_and_lands_the_same_however_the_run_splits() {
    let (seen, mut chip) = run(600);
    let sample = seen[0].0;
    let start = store_pc(&conversion(), 7);
    assert!(
        matches!(
            sample,
            Halt::Change {
                sample: true,
                image: false,
                record: false,
                ..
            }
        ),
        "{sample:?}"
    );
    // Store `k` of three instructions each reaches the bus on cycle `3k + 2`.
    assert_eq!(sample.at(), c(23), "the start at {start:?}");
    let code = Curve::new(&EfuseSet::default(), 0, 3)
        .expect("calibrated")
        .code(GPIO6_VOLTS * 1000.0);
    let word = chip.load_word(DATA).expect("SRAM");
    assert_eq!(word & 0x1_ffff, 1 << 16 | u32::from(code));
    let raised = seen.last().expect("GPIO21 rises").0.at();
    // A bare chip keeps no `RTC_CNTL_RTC_CLK_CONF_REG`, so RTC_FAST_CLK is XTAL_D2 at 20 MHz,
    // and 25 cycles of it are 600 ticks.
    assert!(raised > Tick(sample.at().0 + 600), "{raised:?}");
    for step in [1, 2, 3, 7] {
        let (split, _) = run(step);
        assert_eq!(split, seen, "limits {step} apart");
    }
}

/// The chip's eFuse set feeds the start's check: an initial code the set does not give ends the
/// run at the start's store.
#[test]
fn a_start_with_another_sets_initial_code_ends_the_run_at_its_store() {
    let program = stores(&setup(CTRL2 | START));
    let mut chip = program.chip_on(&[6]);
    let other = EfuseSet::default().with("ADC1_INIT_CODE_ATTEN0", 1);
    chip.use_efuse(other);
    let mut seen = Vec::new();
    while let Some(halt) = chip.run_until(c(200)) {
        seen.push(halt);
    }
    let refused = Refused::Register("SENS", "initial_code");
    assert_eq!(
        seen.last().copied().map(|halt| match halt {
            Halt::Fault(_, fault) => Some(fault),
            _ => None,
        }),
        Some(Some(Fault::Refused(refused, store_pc(&program, 7))))
    );
    assert!(
        !seen
            .iter()
            .any(|halt| matches!(halt, Halt::Change { sample: true, .. })),
        "a refused start samples nothing"
    );
}

/// A pad with no net, an interrupt enable and the digital controller end the run at their
/// stores. A SENS bit the model keeps without running is listed.
#[test]
fn sens_settings_the_model_does_not_run_end_the_run_at_their_store() {
    for (pairs, refused, k) in [
        (
            setup(CTRL2 | START),
            Refused::Register("SENS", "pad_no_net"),
            7,
        ),
        (
            vec![(RTC_CNTL + 0x40, 1 << 11)],
            Refused::Interrupt("SENS"),
            0,
        ),
        (
            vec![(SENS + 0x10, 1 << 31)],
            Refused::Register("SENS", "dig_controller"),
            0,
        ),
        (
            vec![(SENS, 0x2004_0001 | 1 << 28)],
            Refused::Register("SENS", "data_inv"),
            0,
        ),
    ] {
        let program = stores(&pairs);
        let mut chip = program.chip_on(&[21]);
        let mut last = None;
        while let Some(halt) = chip.run_until(c(200)) {
            last = Some(halt);
        }
        assert!(
            matches!(last, Some(Halt::Fault(_, Fault::Refused(found, pc)))
                if found == refused && pc == store_pc(&program, k)),
            "{refused:?}: {last:?}"
        );
    }
    let program = stores(&[(SENS + 0x104, 1 << 31 | 1 << 30)]);
    let mut chip = program.chip();
    while chip.run_until(c(200)).is_some() {}
    let listed: Vec<u32> = chip.unmodeled().map(|(address, _)| address).collect();
    assert_eq!(listed, [SENS + 0x104], "IOMUX_CLK_EN is kept, not run");
}

const MEAS2_CTRL2: u32 = SENS + 0x30;
const ARB_CTRL: u32 = 0x6004_0038;
/// `SAR2_EN_PAD_FORCE`, channel 1's `SAR2_EN_PAD` bit (GPIO12) and `MEAS2_START_FORCE`.
const CTRL2_ADC2: u32 = 1 << 31 | 1 << (19 + 1) | 1 << 18;
/// IDF's `ADC_ARBITER_CONFIG_DEFAULT`: fixed priority, `WIFI_PRIORITY = 2 > RTC_PRIORITY = 1`.
const ARB_IDF: u32 = 0x900 | 1 << 12 | 1 << 4;
const ANA_CONF: u32 = RTC_CNTL + 0x34;
const RF_BOOT: u32 = 0x0040_0000;
const RF_OFF: u32 = 0x2040_0000;
const RF_ON: u32 = 0xf840_0000;
const PWDET_CTRL: u32 = 0x6000_e050;
const PWDET_CONF: u32 = 0x6000_e060;
const PWDET_FE: u32 = 0x6000_6048;
const FREQ: u32 = 0x6000_e0c4;
const PLCP0: u32 = 0x6003_3d08;
const PLCP1: u32 = 0x6003_42f8;
const TX_DESCRIPTOR: u32 = 0x3fca_0000;
const TX_BUFFER: u32 = 0x3fca_0100;
const GPIO12_VOLTS: f64 = 1.10;

/// IDF's writes for a read of ADC2 channel 1 (GPIO12) at 11 dB on the synthetic set, up to
/// `start`, preceded by `before` and with `arb` written to `APB_SARADC_APB_ADC_ARB_CTRL_REG`.
fn setup_adc2(before: &[(u32, u32)], arb: u32, clk_div: u32, start: u32) -> Vec<(u32, u32)> {
    let mut pairs = before.to_vec();
    pairs.extend([
        (SENS + 0x104, 1 << 30),
        (SENS + 0x3c, 3 << 29),
        (SENS + 0x24, 0x4005_0000 | clk_div),
        (SENS + 0x34, 4 << 28),
        (MEAS2_CTRL2, CTRL2_ADC2),
        (ARB_CTRL, arb),
        regi2c(5, 4 << 4),
        regi2c(4, 2020 >> 8),
        regi2c(3, 2020 & 0xff),
        (MEAS2_CTRL2, start),
    ]);
    pairs
}

/// Runs `pairs` then `after`, polls `MEAS2_DONE_SAR`, stores `MEAS2_CTRL2` at `DATA`, and raises
/// GPIO21.
fn adc2_program(pairs: &[(u32, u32)], after: &[(u32, u32)]) -> Program {
    let all: Vec<(u32, u32)> = pairs.iter().chain(after).copied().collect();
    let mut literals: Vec<u32> = all.iter().flat_map(|&(a, v)| [a, v]).collect();
    let more = literals.len();
    literals.extend([MEAS2_CTRL2, DATA, GPIO, 1 << 21]);
    let mut program = Program::new(&literals);
    for k in 0..all.len() {
        program.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
    }
    program.l32r(2, more);
    let poll = program.pc();
    program.rri8(2, 3, 2, 0);
    let imm = poll.wrapping_sub(program.pc() + 4) as u8;
    program.raw(&[0x07, 0x70 | 3, imm]);
    program
        .l32r(4, more + 1)
        .rri8(6, 3, 4, 0)
        .l32r(5, more + 2)
        .l32r(6, more + 3)
        .rri8(6, 6, 5, 0x24)
        .rri8(6, 6, 5, 0x08)
        .raw(&LOOP);
    program
}

/// Runs an ADC2 bare-metal program with optional radio and TX frame buffer, in limits `step`
/// crystal cycles apart through `through`.
fn run_adc2(
    program: &Program,
    radio: bool,
    step: u64,
    through: u64,
) -> (Vec<(Halt, PadDrive)>, Esp32s3) {
    let mut chip = program.chip_on(&[12, 21]);
    if radio {
        chip.soc.restore(ANA_CONF, RF_BOOT);
        chip.use_radio();
        let head: u32 = 1 << 31 | 1 << 30 | 24 << 12 | 24;
        let mut descriptor = Vec::new();
        for word in [head, TX_BUFFER, 0] {
            descriptor.extend(word.to_le_bytes());
        }
        chip.soc.poke(TX_DESCRIPTOR, &descriptor);
        let mut frame = [0u8; 24];
        frame[..4].copy_from_slice(&[0x40, 0, 0, 0]);
        frame[4..10].fill(0xff);
        chip.soc.poke(TX_BUFFER, &frame);
    }
    let mut seen = Vec::new();
    let mut limit = 0;
    while limit < through {
        limit = (limit + step).min(through);
        while let Some(halt) = chip.run_until(c(limit)) {
            if let Halt::Change { sample: true, .. } = halt {
                chip.sample(|gpio| if gpio == 12 { GPIO12_VOLTS } else { 0.0 });
            }
            seen.push((halt, chip.drive(21)));
        }
    }
    (seen, chip)
}

/// ADC2 with Wi-Fi off, or with the radio dozing (`RF_OFF`), samples GPIO12 and returns a valid
/// code (`flag = 0b00`). With PWDET active (`pwdet_always_en`, or a TX frame airing under
/// `rom_tx_pwctrl_bg_init`), an ADC2 start returns `DONE | 0x4000` (`UNSELECTED`) without
/// sampling, and a PWDET start mid-conversion interrupts it with `DONE | 0x8000` (`BREAK`),
/// identically however the run splits.
#[test]
fn adc2_arbitrates_with_radio_pwdet_and_lands_the_same_however_the_run_splits() {
    let expected = Curve::new(&EfuseSet::default(), 1, 3)
        .expect("calibrated")
        .code(GPIO12_VOLTS * 1000.0);

    // 1. Wi-Fi off: works as before.
    let prog_off = adc2_program(&setup_adc2(&[], ARB_IDF, 1, CTRL2_ADC2 | START), &[]);
    let (seen_off, mut chip_off) = run_adc2(&prog_off, false, 600, 600);
    assert_eq!(
        chip_off.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | u32::from(expected)
    );
    assert_eq!(run_adc2(&prog_off, false, 3, 600).0, seen_off);

    // 2. Radio dozing (`RF_OFF`) with `rom_en_pwdet` + `pwdet_always_en` armed: RF TX is off, so
    //    PWDET is idle and ADC2 returns the real code.
    let dozing = [
        (ANA_CONF, RF_OFF),
        (PWDET_FE, 0x80),
        (PWDET_CTRL, 0xc1),
        (PWDET_CONF, 0x02),
    ];
    let prog_doze = adc2_program(&setup_adc2(&dozing, ARB_IDF, 1, CTRL2_ADC2 | START), &[]);
    let (_, mut chip_doze) = run_adc2(&prog_doze, true, 600, 600);
    assert_eq!(
        chip_doze.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | u32::from(expected)
    );

    // 3. RF on + `pwdet_always_en`: ADC2 start is not started (`flag = 0b01`, `0x4000`), no sample.
    let pwdet_on = [(ANA_CONF, RF_ON), (PWDET_FE, 0x80), (PWDET_CTRL, 0xc1)];
    let prog_busy = adc2_program(&setup_adc2(&pwdet_on, ARB_IDF, 1, CTRL2_ADC2 | START), &[]);
    let (seen_busy, mut chip_busy) = run_adc2(&prog_busy, true, 600, 600);
    assert_eq!(
        chip_busy.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | 0x4000
    );
    assert!(
        !seen_busy
            .iter()
            .any(|(halt, _)| matches!(halt, Halt::Change { sample: true, .. })),
        "blocked start samples nothing"
    );

    // 4. RF on + background TX PWDET + queued TX frame starting 50 us (24,000 ticks) after PLCP0,
    //    while a slow ADC2 conversion (`clk_div = 50`, 30,000 ticks) runs across `frame.start`:
    //    PWDET interrupts the conversion with `flag = 0b10` (`0x8000`).
    let plcp0 = 1 << 31 | 1 << 30 | (TX_DESCRIPTOR & 0xf_ffff);
    let tx_before = [
        (ANA_CONF, RF_ON),
        (FREQ, (1 << 8) | (2 * 12)),
        (PWDET_FE, 0x80),
        (PWDET_CTRL, 0xc0),
        (PWDET_CONF, 0x02),
        (PLCP1, 24),
        (PLCP0, plcp0),
    ];
    let prog_break = adc2_program(
        &setup_adc2(&tx_before, ARB_IDF, 50, CTRL2_ADC2 | START),
        &[],
    );
    let (seen_break, mut chip_break) = run_adc2(&prog_break, true, 4000, 4000);
    assert_eq!(
        chip_break.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | 0x8000
    );
    for step in [7, 19, 101] {
        let (split, _) = run_adc2(&prog_break, true, step, 4000);
        assert_eq!(split, seen_break, "break limits {step} apart");
    }

    // 5. Mid-conversion preemption by a software PWDET write (`pwdet_always_en` set after start):
    //    ADC2 starts while PWDET is idle, gets interrupted with `flag = 0b10` (`0x8000`).
    let idle_rf = [(ANA_CONF, RF_ON), (PWDET_FE, 0x80), (PWDET_CTRL, 0xc0)];
    let prog_sw_break = adc2_program(
        &setup_adc2(&idle_rf, ARB_IDF, 1, CTRL2_ADC2 | START),
        &[(PWDET_CTRL, 0xc1)],
    );
    let (seen_sw, mut chip_sw) = run_adc2(&prog_sw_break, true, 600, 600);
    assert_eq!(
        chip_sw.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | 0x8000
    );
    for step in [1, 2, 3, 7] {
        let (split, _) = run_adc2(&prog_sw_break, true, step, 600);
        assert_eq!(split, seen_sw, "sw break limits {step} apart");
    }
}

/// An unmasked arbiter at `APB_CLK <= 8 MHz` (`XTAL / 5`) ends the run as `SENS` `arbiter_clock`,
/// while masking it (`GRANT_FORCE | RTC_FORCE`) lets ADC2 run; fair mode under contention ends
/// the run as `SENS` `arbiter_fair`.
#[test]
fn adc2_arbiter_refuses_slow_apb_clock_and_contended_fair_mode() {
    const SYSCLK_CONF: u32 = 0x600c_0060;
    // XTAL / (4 + 1) = 8 MHz APB_CLK.
    let slow_apb = [(SYSCLK_CONF, 4)];
    let prog_slow = stores(&setup_adc2(&slow_apb, ARB_IDF, 1, CTRL2_ADC2 | START));
    let mut chip = prog_slow.chip_on(&[12]);
    let mut last = None;
    while let Some(halt) = chip.run_until(c(400)) {
        last = Some(halt);
    }
    assert!(
        matches!(
            last,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SENS", "arbiter_clock"), _)
            ))
        ),
        "slow APB unmasked: {last:?}"
    );

    // Masking the arbiter (`GRANT_FORCE | RTC_FORCE`) succeeds at 8 MHz APB_CLK.
    let prog_masked = adc2_program(
        &setup_adc2(&slow_apb, 1 << 5 | 1 << 3, 1, CTRL2_ADC2 | START),
        &[],
    );
    let (_, mut chip_masked) = run_adc2(&prog_masked, false, 2000, 2000);
    let expected = Curve::new(&EfuseSet::default(), 1, 3)
        .expect("calibrated")
        .code(GPIO12_VOLTS * 1000.0);
    assert_eq!(
        chip_masked.load_word(DATA).unwrap() & 0x1_ffff,
        1 << 16 | u32::from(expected)
    );

    // Fair mode (`FIX_PRIORITY = 0`, reset `0x900`) under active PWDET ends as `arbiter_fair`.
    let pwdet_on = [(ANA_CONF, RF_ON), (PWDET_FE, 0x80), (PWDET_CTRL, 0xc1)];
    let prog_fair = stores(&setup_adc2(&pwdet_on, 0x900, 1, CTRL2_ADC2 | START));
    let mut chip_fair = prog_fair.chip_on(&[12]);
    chip_fair.soc.restore(ANA_CONF, RF_BOOT);
    chip_fair.use_radio();
    let mut last = None;
    while let Some(halt) = chip_fair.run_until(c(400)) {
        last = Some(halt);
    }
    assert!(
        matches!(
            last,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("SENS", "arbiter_fair"), _)
            ))
        ),
        "contended fair mode: {last:?}"
    );
}

/// Disarming background PWDET (`PWDET_CONF`, `PWDET_FE`, or `PWDET_CTRL` gates) after ADC2 starts
/// and before a queued TX frame goes on the air cancels the pending preemption so ADC2 converts
/// normally, matching disarming before the start; re-arming before the frame airs preempts again;
/// and step splits match. The same holds in fair mode: disarming avoids `arbiter_fair`, while
/// leaving it armed faults at the frame start.
#[test]
fn adc2_disarming_background_pwdet_before_frame_start_converts_normally() {
    let expected = Curve::new(&EfuseSet::default(), 1, 3)
        .expect("calibrated")
        .code(GPIO12_VOLTS * 1000.0);
    let expected_word = 1 << 16 | u32::from(expected);
    let plcp0 = 1 << 31 | 1 << 30 | (TX_DESCRIPTOR & 0xf_ffff);
    let tx_armed = vec![
        (ANA_CONF, RF_ON),
        (FREQ, (1 << 8) | (2 * 12)),
        (PWDET_FE, 0x80),
        (PWDET_CTRL, 0xc0),
        (PWDET_CONF, 0x02),
        (PLCP1, 24),
        (PLCP0, plcp0),
    ];
    let run_case = |before: &[(u32, u32)], arb: u32, after: &[(u32, u32)], step: u64| {
        let prog = adc2_program(&setup_adc2(before, arb, 50, CTRL2_ADC2 | START), after);
        let (seen, mut chip) = run_adc2(&prog, true, step, 4000);
        (chip.load_word(DATA).unwrap(), seen)
    };

    // Baseline: disarm before the ADC2 start.
    let mut disarmed_before = tx_armed.clone();
    disarmed_before.push((PWDET_CONF, 0));
    let (before_word, _) = run_case(&disarmed_before, ARB_IDF, &[], 4000);
    assert_eq!(before_word & 0x1_ffff, expected_word, "disarm before start");

    // All three disarm writes after ADC2 starts, before the queued frame airs.
    for (name, disarm) in [
        ("PWDET_CONF", (PWDET_CONF, 0)),
        ("PWDET_FE", (PWDET_FE, 0)),
        ("PWDET_CTRL", (PWDET_CTRL, 0)),
    ] {
        let (after_word, seen) = run_case(&tx_armed, ARB_IDF, &[disarm], 4000);
        assert_eq!(
            after_word, before_word,
            "{name} cleared after start should match disarm before start"
        );
        for step in [7, 19, 101] {
            let (split_word, split_seen) = run_case(&tx_armed, ARB_IDF, &[disarm], step);
            assert_eq!(split_word, after_word, "{name} step {step} word");
            assert_eq!(split_seen, seen, "{name} step {step} halts");
        }
    }

    // Disarm then re-arm before the frame goes on the air: preemption still fires (`FLAG_BREAK`).
    let rearm = [(PWDET_CONF, 0), (PWDET_CONF, 0x02)];
    let (rearm_word, rearm_seen) = run_case(&tx_armed, ARB_IDF, &rearm, 4000);
    assert_eq!(
        rearm_word & 0x1_ffff,
        1 << 16 | 0x8000,
        "re-armed before frame start"
    );
    for step in [7, 19, 101] {
        let (split_word, split_seen) = run_case(&tx_armed, ARB_IDF, &rearm, step);
        assert_eq!(split_word, rearm_word, "rearm step {step} word");
        assert_eq!(split_seen, rearm_seen, "rearm step {step} halts");
    }

    // Fair mode (`0x900`): disarming before frame start converts normally; leaving it armed
    // faults as `arbiter_fair` consistently across step splits.
    let (fair_ok, _) = run_case(&tx_armed, 0x900, &[(PWDET_CONF, 0)], 4000);
    assert_eq!(
        fair_ok & 0x1_ffff,
        expected_word,
        "fair mode disarmed before frame start"
    );
    let (_, fair_seen) = run_case(&tx_armed, 0x900, &[], 4000);
    assert!(
        matches!(
            fair_seen.last(),
            Some((
                Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("SENS", "arbiter_fair"), _)
                ),
                _
            ))
        ),
        "fair mode armed at frame start: {fair_seen:?}"
    );
    for step in [7, 19, 101] {
        let (_, split_seen) = run_case(&tx_armed, 0x900, &[], step);
        assert_eq!(split_seen, fair_seen, "fair armed step {step}");
    }
}

/// Priority 3 in `ADC_ARB_WIFI_PRIORITY` or `ADC_ARB_RTC_PRIORITY` (outside IDF's documented 0..=2
/// range) is refused with the named `arbiter` reason when the arbiter is unmasked.
#[test]
fn adc2_arbiter_refuses_priority_three() {
    const FIX: u32 = 1 << 12;
    for arb in [
        FIX | 3 << 10 | 1 << 8,
        FIX | 3 << 10 | 2 << 8,
        FIX | 1 << 10 | 3 << 8,
        FIX | 2 << 10 | 3 << 8,
        3 << 10 | 1 << 8,
        2 << 10 | 3 << 8,
    ] {
        let prog = stores(&setup_adc2(&[], arb, 1, CTRL2_ADC2 | START));
        let mut chip = prog.chip_on(&[12]);
        let mut last = None;
        while let Some(halt) = chip.run_until(c(400)) {
            last = Some(halt);
        }
        assert!(
            matches!(
                last,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("SENS", "arbiter"), _)
                ))
            ),
            "priority 3 arb={arb:#x}: {last:?}"
        );
    }
}
