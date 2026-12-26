use orbe_model::{Cx, Device, Drive, Fields, Levels, Time, Value, View};

use super::model::{
    ISEG_HOLD, ISET_DROP_V, ISET_RESISTANCE_OHM, Max7219, T_DO_PS, WATCH_CLK, WATCH_DIN,
    WATCH_HEAD, WATCH_LOAD, WATCH_SUPPLY, table11_iseg,
};

const US: u64 = 1_000_000;

fn at(ps: u64) -> Time {
    Time::from_ps(ps)
}

fn levels(din: bool, clk: bool, load: bool, supply: bool) -> Levels {
    let mut bits = [false; 4];
    bits[WATCH_DIN] = din;
    bits[WATCH_CLK] = clk;
    bits[WATCH_LOAD] = load;
    bits[WATCH_SUPPLY] = supply;
    Levels::from_slice(&bits)
}

fn make_chip(vled_mv: i64) -> Max7219 {
    let fields = [
        ("vled_mv", Value::Int(vled_mv)),
        ("shutdown_na", Value::Int(150_000)),
        ("logic_na", Value::Int(8_000_000)),
        ("holds_above_mv", Value::Int(4_000)),
    ];
    Max7219::new(&Fields::new(&fields)).expect("valid params")
}

/// Computes `V(ISET)` for a given `VCC` and `RSET` resistor connected between `VCC` and `ISET`.
fn v_iset_for(vcc: f64, rset_ohm: f64) -> f64 {
    let i = (vcc - ISET_DROP_V) / (rset_ohm + ISET_RESISTANCE_OHM);
    ISET_DROP_V + i * ISET_RESISTANCE_OHM
}

fn power_on(chip: &mut Max7219, vcc: f64, rset_ohm: f64) {
    let mut cx = Cx::default();
    chip.sample(&mut cx, Time::ZERO, &[vcc, v_iset_for(vcc, rset_ohm)]);
    chip.input(&mut cx, Time::ZERO, levels(false, false, true, true));
}

/// Shifts a 16-bit word MSB-first and optionally pulses LOAD high at the end.
/// Returns `(shifted_out, broken_rule)`.
fn shift_word(
    chip: &mut Max7219,
    t: &mut u64,
    word: u16,
    latch: bool,
) -> (u16, Option<&'static str>) {
    let mut shifted_out = 0u16;
    let mut broken = None;
    let mut feed = |chip: &mut Max7219, time: u64, lv: Levels| {
        let mut cx = Cx::default();
        chip.input(&mut cx, at(time), lv);
        if broken.is_none() {
            broken = cx.broken().map(|(r, _)| r);
        }
    };
    *t += US;
    feed(chip, *t, levels(false, false, false, true));
    for bit_idx in (0..16).rev() {
        let din = (word >> bit_idx) & 1 != 0;
        let dout = chip.drive().get(0) == Drive::High;
        shifted_out = (shifted_out << 1) | u16::from(dout);
        *t += US;
        feed(chip, *t, levels(din, false, false, true));
        *t += US;
        feed(chip, *t, levels(din, true, false, true));
        *t += US;
        feed(chip, *t, levels(din, false, false, true));
        let mut cx = Cx::default();
        if let Some(stop) = chip.run_until(&mut cx, at(*t + T_DO_PS)) {
            assert_eq!(stop.at, at(*t + T_DO_PS));
        }
    }
    if latch {
        *t += US;
        feed(chip, *t, levels(false, false, true, true));
    }
    (shifted_out, broken)
}

fn frame_of(chip: &Max7219) -> [u8; 64] {
    let View::Screen { frame, .. } = chip.view() else {
        panic!("max7219 shows a screen");
    };
    frame.try_into().expect("64 bytes")
}

#[test]
fn powers_up_in_shutdown_and_blanked() {
    let mut chip = make_chip(1_850);
    power_on(&mut chip, 5.0, 10_000.0);
    assert_eq!(frame_of(&chip), [0; 64]);
    assert!((chip.draw().amps - 150e-6).abs() < 1e-9);
    let View::Screen { panel, .. } = chip.view() else {
        panic!();
    };
    assert!(!panel.on);
    assert!(panel.asleep);
    assert_eq!(panel.settings.get("scan_limit"), Some(0));
    assert_eq!(panel.settings.get("intensity"), Some(0));
    assert_eq!(panel.settings.get("decode_mode"), Some(0));
    assert_eq!(panel.settings.get("display_test"), Some(0));
}

#[test]
fn table11_matches_all_twenty_datasheet_points_and_interpolation() {
    // Maxim MAX7219/MAX7221 Table 11 (p. 11): all 20 (RSET, VLED) -> ISEG points.
    let vleds = [1.5, 2.0, 2.5, 3.0, 3.5];
    let rows = [
        (0.040, [12_200.0, 11_800.0, 11_000.0, 10_600.0, 9_690.0]),
        (0.030, [17_800.0, 17_100.0, 15_800.0, 15_000.0, 14_000.0]),
        (0.020, [29_800.0, 28_000.0, 25_900.0, 24_500.0, 22_600.0]),
        (0.010, [66_700.0, 63_700.0, 59_300.0, 55_400.0, 51_200.0]),
    ];
    for (iseg, rsets) in rows {
        for (vled, rset) in vleds.into_iter().zip(rsets) {
            let got = table11_iseg(rset, vled);
            assert!(
                (got - iseg).abs() < 1e-6,
                "VLED={vled} RSET={rset}: got {got}, expected {iseg}"
            );
        }
    }
    // 9.53 kohm at VLED = 3.5 V (~VOUT = V+ - 1 V) sits near the 40 mA typ electrical spec;
    // at VLED = 1.85 V it extrapolates cleanly above 40 mA per Table 11's conductance slope.
    assert!((table11_iseg(9_530.0, 3.5) - 0.04055).abs() < 1e-4);
    assert!((table11_iseg(10_000.0, 3.5) - 0.03899).abs() < 1e-4);
    assert!((table11_iseg(9_530.0, 1.85) - 0.04805).abs() < 1e-4);
    assert!((table11_iseg(10_000.0, 1.85) - 0.04617).abs() < 1e-4);
    // Larger RSET lowers current monotonically across the range.
    assert!(table11_iseg(20_000.0, 1.85) < table11_iseg(10_000.0, 1.85));
    assert!(table11_iseg(100_000.0, 2.0) < table11_iseg(63_700.0, 2.0));
}

#[test]
fn registers_intensity_scan_limit_shutdown_and_display_test() {
    let mut chip = make_chip(2_000);
    power_on(&mut chip, 5.0, 11_800.0); // exactly 40 mA at VLED = 2.0 V
    assert!((chip.iseg_a() - 0.040).abs() < 1e-4);
    let mut t = 0;

    // Wake up, scan all 8 digits, intensity 15 (31/32), write row 0 = 0xAA and row 7 = 0x55
    shift_word(&mut chip, &mut t, 0x0C01, true); // normal operation
    shift_word(&mut chip, &mut t, 0x0B07, true); // scan limit = 7 (8 digits)
    shift_word(&mut chip, &mut t, 0x0A0F, true); // intensity = 15 (31/32)
    shift_word(&mut chip, &mut t, 0x01AA, true); // digit 0 = 1010_1010
    shift_word(&mut chip, &mut t, 0x0855, true); // digit 7 = 0101_0101

    let expected_dot = 0.040 * (31.0 / 32.0) / 8.0;
    assert!((chip.dot_a() - expected_dot).abs() < 1e-5);
    let f = frame_of(&chip);
    assert!(f[0] > 0 && f[1] == 0 && f[2] > 0 && f[7] == 0);
    assert!(f[56] == 0 && f[57] > 0 && f[63] > 0);
    // Supply draw = 8 mA + 8 lit dots * expected_dot
    assert!((chip.draw().amps - (0.008 + 8.0 * expected_dot)).abs() < 1e-4);

    // Lower intensity to 0 (1/32): brightness drops by 31x
    shift_word(&mut chip, &mut t, 0x0A00, true);
    assert!((chip.dot_a() - (0.040 * (1.0 / 32.0) / 8.0)).abs() < 1e-5);
    assert!(frame_of(&chip)[0] > 0 && frame_of(&chip)[0] < f[0]);

    // Reduce scan limit to 3 (4 digits): row 7 blanks, row 0 doubles in brightness
    shift_word(&mut chip, &mut t, 0x0B03, true);
    assert!((chip.dot_a() - (0.040 * (1.0 / 32.0) / 4.0)).abs() < 1e-5);
    assert_eq!(frame_of(&chip)[57], 0);
    assert!(frame_of(&chip)[0] > 0);

    // Shutdown blanks display and drops draw to 150 uA, retaining digits
    shift_word(&mut chip, &mut t, 0x0C00, true);
    assert_eq!(frame_of(&chip), [0; 64]);
    assert!((chip.draw().amps - 150e-6).abs() < 1e-9);
    assert_eq!(chip.digits()[0], 0xAA);

    // Display test overrides shutdown, scan limit, and intensity: all 64 LEDs at 31/32, N = 8
    shift_word(&mut chip, &mut t, 0x0F01, true);
    assert!(frame_of(&chip).iter().all(|&px| px > 0));
    assert!((chip.dot_a() - expected_dot).abs() < 1e-5);
    // Leaving display test returns to shutdown (blank)
    shift_word(&mut chip, &mut t, 0x0F00, true);
    assert_eq!(frame_of(&chip), [0; 64]);
}

#[test]
fn code_b_decode_mode_and_noop_and_undefined_register() {
    let mut chip = make_chip(2_000);
    power_on(&mut chip, 5.0, 11_800.0);
    let mut t = 0;

    shift_word(&mut chip, &mut t, 0x0C01, true);
    shift_word(&mut chip, &mut t, 0x0B01, true); // 2 digits
    shift_word(&mut chip, &mut t, 0x0901, true); // Code B on digit 0 only
    shift_word(&mut chip, &mut t, 0x0180, true); // '0' + DP -> 0xFE
    shift_word(&mut chip, &mut t, 0x0201, true); // raw 0x01 -> only col 7 (G)

    let f = frame_of(&chip);
    // Row 0 = 0xFE = 1111_1110 (DP..F lit, G dark)
    assert!(f[0..7].iter().all(|&px| px > 0));
    assert_eq!(f[7], 0);
    // Row 1 = 0x01 = 0000_0001
    assert!(f[8..15].iter().all(|&px| px == 0));
    assert!(f[15] > 0);

    // No-op does nothing
    shift_word(&mut chip, &mut t, 0x00FF, true);
    assert_eq!(frame_of(&chip), f);

    // Undefined address 0xD warns protocol rule `command` and leaves display untouched
    let (_, broken) = shift_word(&mut chip, &mut t, 0x0D42, true);
    assert_eq!(broken, Some("command"));
    assert_eq!(frame_of(&chip), f);
}

#[test]
fn dout_shifts_out_16_clocks_later_and_missing_load_does_not_latch() {
    let mut chip = make_chip(2_000);
    power_on(&mut chip, 5.0, 11_800.0);
    let mut t = 0;

    // Shift 0x0C01 WITHOUT LOAD: display stays blank
    let _ = shift_word(&mut chip, &mut t, 0x0C01, false);
    assert_eq!(frame_of(&chip), [0; 64]);

    // Shift 0xA53C next: DOUT shifts out 0x0C01 over the 16 clocks!
    let (out, _) = shift_word(&mut chip, &mut t, 0xA53C, false);
    assert_eq!(out, 0x0C01);
    let (out2, _) = shift_word(&mut chip, &mut t, 0x0000, false);
    assert_eq!(out2, 0xA53C);
}

#[test]
fn open_iset_and_unpowered_blank_the_display() {
    let mut chip = make_chip(2_000);
    let mut cx = Cx::default();
    // Open ISET -> V_ISET == ISET_DROP_V -> i_iset == 0 -> blank, logic draw only (8 mA)
    chip.sample(&mut cx, Time::ZERO, &[5.0, ISET_DROP_V]);
    chip.input(&mut cx, Time::ZERO, levels(false, false, true, true));
    let mut t = 0;
    shift_word(&mut chip, &mut t, 0x0C01, true);
    shift_word(&mut chip, &mut t, 0x01FF, true);
    assert_eq!(frame_of(&chip), [0; 64]);
    assert!((chip.draw().amps - 0.008).abs() < 1e-6);

    // Dip to 3.3 V / 2.5 V / 2.0 V / 1.8 V (down to the release floor) keeps registers intact,
    // and a lit part takes the RSET it now sees, which moves it past ISEG_HOLD.
    for vcc in [3.999, 3.3, 2.5, 2.0, 1.8] {
        let mut cx = Cx::default();
        chip.sample(&mut cx, at(t + US), &[vcc, v_iset_for(vcc, 10_000.0)]);
        assert_eq!(chip.digits()[0], 0xFF, "vcc={vcc}");
        assert!(frame_of(&chip)[0] > 0, "vcc={vcc}");
    }

    // Below 1.8 V release floor: resets, blanks, and the host stamps released_draw (0 A).
    chip.sample(&mut cx, at(t + 2 * US), &[1.7, 0.0]);
    chip.input(&mut cx, at(t + 2 * US), levels(false, false, false, false));
    assert_eq!(chip.digits()[0], 0x00);
    assert_eq!(frame_of(&chip), [0; 64]);
    assert_eq!(chip.released_draw().amps, 0.0);
    assert!((chip.draw().amps - 150e-6).abs() < 1e-9);
}

/// The host passes both samples the chip declares. A slice without them is a host bug, and
/// reading it as 0 V would clear a powered chip's registers with no warning.
#[test]
#[should_panic(expected = "a max7219 sample carries V+ and ISET, and this one has 0 volts")]
fn a_sample_without_v_plus_and_iset_is_a_host_bug() {
    let mut chip = make_chip(2_000);
    power_on(&mut chip, 5.0, 10_000.0);
    let mut t = 0;
    shift_word(&mut chip, &mut t, 0x01FF, true);
    assert_eq!(chip.digits()[0], 0xFF);
    chip.sample(&mut Cx::default(), at(t + US), &[]);
}

#[test]
fn dot_ua_setting_does_not_clip_past_u16_max() {
    let mut chip = make_chip(1_850);
    power_on(&mut chip, 6.5, 1_000.0);
    let mut t = 0;
    shift_word(&mut chip, &mut t, 0x0F01, true); // display test: all 64 dots at 31/32
    let View::Screen { panel, .. } = chip.view() else {
        panic!("max7219 shows a screen");
    };
    let dot_ua = panel.settings.get("dot_ua").unwrap();
    assert!(dot_ua > u32::from(u16::MAX), "dot_ua clipped: {dot_ua}");
    assert!((f64::from(dot_ua) - 65_920.0).abs() < 200.0, "{dot_ua}");
}

fn make_chained(chain: i64) -> Max7219 {
    let fields = [("vled_mv", Value::Int(2_000)), ("chain", Value::Int(chain))];
    Max7219::new(&Fields::new(&fields)).expect("valid params")
}

/// The levels of a part `chain` places behind the head, which also watches the head's `DIN`.
fn chained_levels(din: bool, clk: bool, load: bool, head: bool) -> Levels {
    let mut bits = [false; 5];
    bits[WATCH_DIN] = din;
    bits[WATCH_CLK] = clk;
    bits[WATCH_LOAD] = load;
    bits[WATCH_SUPPLY] = true;
    bits[WATCH_HEAD] = head;
    Levels::from_slice(&bits)
}

/// A chain of `n` powered parts, the head first, each with `LOAD` high.
fn chain_of(n: i64) -> Vec<Max7219> {
    (0..n)
        .map(|k| {
            let mut chip = make_chained(k);
            let mut cx = Cx::default();
            chip.sample(&mut cx, Time::ZERO, &[5.0, v_iset_for(5.0, 10_000.0)]);
            chip.input(
                &mut cx,
                Time::ZERO,
                chained_levels(false, false, true, false),
            );
            chip
        })
        .collect()
}

/// Drives `bytes` into `chain` on its pins, most significant bit first, each part's `DIN` on
/// the `DOUT` of the part before it, `LOAD` low through them and rising after.
fn clock_in(chain: &mut [Max7219], t: &mut u64, bytes: &[u8]) {
    let feed = |chain: &mut [Max7219], t: u64, clk: bool, load: bool, head: bool| {
        let dins: Vec<bool> = std::iter::once(head)
            .chain(chain.iter().map(|chip| chip.drive().get(0) == Drive::High))
            .collect();
        for (k, chip) in chain.iter_mut().enumerate() {
            chip.input(
                &mut Cx::default(),
                at(t),
                chained_levels(dins[k], clk, load, head),
            );
        }
    };
    *t += US;
    feed(chain, *t, false, false, false);
    for &byte in bytes {
        for bit in (0..8).rev() {
            let head = (byte >> bit) & 1 != 0;
            *t += US;
            feed(chain, *t, false, false, head);
            *t += US;
            feed(chain, *t, true, false, head);
            *t += US;
            feed(chain, *t, false, false, head);
            for chip in chain.iter_mut() {
                let _ = chip.run_until(&mut Cx::default(), at(*t + T_DO_PS));
            }
        }
    }
    *t += US;
    feed(chain, *t, false, true, false);
}

/// Sends `bytes` to `chain` as one record, `LOAD` low through it and rising after.
fn take_in(chain: &mut [Max7219], t: &mut u64, bytes: &[u8]) {
    *t += US;
    for chip in chain.iter_mut() {
        chip.input(
            &mut Cx::default(),
            at(*t),
            chained_levels(false, false, false, false),
        );
    }
    *t += US;
    for chip in chain.iter_mut() {
        chip.take_bits(at(*t), bits(bytes));
        let _ = chip.run_until(&mut Cx::default(), at(*t + T_DO_PS));
    }
    *t += US;
    for chip in chain.iter_mut() {
        chip.input(
            &mut Cx::default(),
            at(*t),
            chained_levels(false, false, true, false),
        );
    }
}

/// What a record leaves in each part of a chain, its register, its digits and its `DOUT`.
fn state(chain: &[Max7219]) -> Vec<(u16, [u8; 8], Drive)> {
    chain
        .iter()
        .map(|chip| (chip.shift(), chip.digits(), chip.drive().get(0)))
        .collect()
}

#[test]
fn a_record_shifts_one_part_as_its_clocks_do() {
    let words: [&[u8]; 3] = [&[0x0C, 0x01], &[0x01, 0xA5], &[0x08, 0x3C, 0x02]];
    let (mut pins, mut records) = (chain_of(1), chain_of(1));
    let (mut t, mut u) = (0, 0);
    for bytes in words {
        clock_in(&mut pins, &mut t, bytes);
        take_in(&mut records, &mut u, bytes);
        assert_eq!(state(&records), state(&pins), "after {bytes:02x?}");
    }
    assert_eq!(records[0].digits()[0], 0xA5);
    assert_eq!(frame_of(&records[0]), frame_of(&pins[0]));
}

#[test]
fn a_record_shifts_a_chain_of_four_as_its_clocks_do() {
    // MD_MAX72XX writes one word per part, the last part's first, and a no-op word skips a
    // part, so each record leaves every part its own word.
    let records_sent: [&[u8]; 4] = [
        &[0x0C, 0x01, 0x0C, 0x01, 0x0C, 0x01, 0x0C, 0x01],
        &[0x01, 0x11, 0x01, 0x22, 0x01, 0x33, 0x01, 0x44],
        &[0x02, 0x55, 0x00, 0x00, 0x02, 0x66, 0x00, 0x00],
        &[0x03, 0x77, 0x03],
    ];
    let (mut pins, mut records) = (chain_of(4), chain_of(4));
    let (mut t, mut u) = (0, 0);
    for bytes in records_sent {
        clock_in(&mut pins, &mut t, bytes);
        take_in(&mut records, &mut u, bytes);
        assert_eq!(state(&records), state(&pins), "after {bytes:02x?}");
    }
    let firsts: Vec<u8> = records.iter().map(|chip| chip.digits()[0]).collect();
    assert_eq!(firsts, [0x44, 0x33, 0x22, 0x11]);
    // The record mixes a part's bits into the next. The torn last word leaves bits in two
    // parts' registers, as the clocks do.
    assert_ne!(records[0].shift(), 0);
}

#[test]
fn a_part_behind_the_head_keeps_the_bits_its_clocks_passed_it_before_a_record() {
    // Half a word goes on the pins, the rest as a record, as when a bus ran on its edges
    // before it ran as records.
    let (mut pins, mut mixed) = (chain_of(2), chain_of(2));
    let (mut t, mut u) = (0, 0);
    clock_in(&mut pins, &mut t, &[0x01, 0x5A, 0x01, 0xC3]);
    clock_in(&mut mixed, &mut u, &[0x01, 0x5A]);
    take_in(&mut mixed, &mut u, &[0x01, 0xC3]);
    assert_eq!(state(&mixed), state(&pins));
    assert_eq!(mixed[1].digits()[0], 0x5A);
}

/// A rise of `CLK` the host shows after a record whose bits already hold it shifts nothing in
/// any part of the chain, so `LOAD` latches what the clocks would have.
#[test]
fn a_rise_a_record_already_holds_shifts_nothing() {
    let words = [0x01, 0x5A, 0x01, 0xC3];
    let (mut pins, mut records) = (chain_of(2), chain_of(2));
    let mut t = 0;
    clock_in(&mut pins, &mut t, &words);
    let feed = |chain: &mut [Max7219], t: u64, clk: bool, load: bool, din: bool| {
        for chip in chain.iter_mut() {
            chip.input(
                &mut Cx::default(),
                at(t),
                chained_levels(din, clk, load, din),
            );
        }
    };
    feed(&mut records, US, false, false, false);
    for chip in records.iter_mut() {
        chip.take_bits(at(2 * US), bits(&words));
        chip.hold_rise();
    }
    // The clock rises late with `DIN` high, then falls, then `LOAD` rises.
    feed(&mut records, 3 * US, true, false, true);
    feed(&mut records, 4 * US, false, false, true);
    feed(&mut records, 5 * US, false, true, false);
    let held = |chain: &[Max7219]| -> Vec<(u16, [u8; 8])> {
        chain
            .iter()
            .map(|chip| (chip.shift(), chip.digits()))
            .collect()
    };
    assert_eq!(held(&records), held(&pins));
    assert_eq!(records[0].digits()[0], 0xC3);
    assert_eq!(records[1].digits()[0], 0x5A);
}

/// The bits of `bytes`, most significant first.
fn bits(bytes: &[u8]) -> Vec<bool> {
    (bytes.iter())
        .flat_map(|&byte| (0..8).rev().map(move |k| byte >> k & 1 != 0))
        .collect()
}

#[test]
fn an_unpowered_part_takes_no_record() {
    let mut chip = make_chained(0);
    chip.take_bits(at(US), bits(&[0x01, 0xFF]));
    assert_eq!(chip.shift(), 0);
}

#[test]
fn a_chain_place_past_seven_is_refused() {
    let fields = [("vled_mv", Value::Int(2_000)), ("chain", Value::Int(8))];
    assert!(Max7219::new(&Fields::new(&fields)).is_err());
}

/// `ISEG` from `V+` and `RSET` as the chip computes it, with no rounding.
fn iseg_at(vcc: f64, rset_ohm: f64, vled: f64) -> f64 {
    table11_iseg(rset_ohm, vled) * (vcc - ISET_DROP_V) / (5.0 - ISET_DROP_V)
}

#[test]
fn a_lit_dot_takes_the_rail_at_each_write_and_holds_it_within_the_bound() {
    let mut chip = make_chip(1_850);
    power_on(&mut chip, 4.71, 10_000.0);
    let mut cx = Cx::default();
    let mut t = 0;
    shift_word(&mut chip, &mut t, 0x0C01, true);
    shift_word(&mut chip, &mut t, 0x0B07, true);
    shift_word(&mut chip, &mut t, 0x0A06, true);
    shift_word(&mut chip, &mut t, 0x01FF, true);
    let lit = chip.iseg_a();
    assert!((lit - iseg_at(4.71, 10_000.0, 1.85)).abs() < 1e-12, "{lit}");
    let frame = frame_of(&chip);
    let volts = |vcc: f64, rset: f64| [vcc, v_iset_for(vcc, rset)];
    // Between writes the rail moves under ISEG_HOLD, and the lit dots keep the current of the
    // last write. The margin says so before the sample does.
    for vcc in [4.70, 4.72, 4.705] {
        assert!(chip.margin(&volts(vcc, 10_000.0)) > 0.0, "vcc={vcc}");
        t += US;
        chip.sample(&mut cx, at(t), &volts(vcc, 10_000.0));
        assert_eq!(chip.iseg_a(), lit, "vcc={vcc}");
        assert_eq!(frame_of(&chip), frame, "vcc={vcc}");
    }
    // Past it, the sample takes the rail, unrounded, and holds that.
    let past = volts(4.69, 10_000.0);
    assert!(iseg_at(4.69, 10_000.0, 1.85) < lit * (1.0 - ISEG_HOLD));
    assert!(chip.margin(&past) <= 0.0);
    t += US;
    chip.sample(&mut Cx::default(), at(t), &past);
    let taken = iseg_at(4.69, 10_000.0, 1.85);
    assert!((chip.iseg_a() - taken).abs() < 1e-12, "{}", chip.iseg_a());
    assert!(chip.margin(&past) > 0.0);
    // So does a change of RSET, the sheet's brightness control, at the same rail.
    let dimmed = volts(4.69, 30_000.0);
    assert!(chip.margin(&dimmed) <= 0.0);
    t += US;
    let mut drew = Cx::default();
    chip.sample(&mut drew, at(t), &dimmed);
    let taken = iseg_at(4.69, 30_000.0, 1.85);
    assert!((chip.iseg_a() - taken).abs() < 1e-12, "{}", chip.iseg_a());
    assert_ne!(frame_of(&chip), frame);
    assert!(drew.drawn().is_some(), "a dimmed frame is a display row");
    // A write takes the rail of the landing it latches at, here 4.75 V, unrounded, a no-op
    // write among them.
    t += US;
    chip.sample(&mut Cx::default(), at(t), &volts(4.75, 10_000.0));
    shift_word(&mut chip, &mut t, 0x0000, true);
    let next = iseg_at(4.75, 10_000.0, 1.85);
    assert!((chip.iseg_a() - next).abs() < 1e-12, "{}", chip.iseg_a());
    assert!(((next * 1e4).round() * 1e-4 - next).abs() > 1e-6, "{next}");
    // A dark matrix follows the rail at every sample, and holds nothing.
    shift_word(&mut chip, &mut t, 0x0C00, true);
    assert_eq!(chip.margin(&volts(4.5, 10_000.0)), f64::INFINITY);
    chip.sample(&mut Cx::default(), at(t + US), &volts(4.5, 10_000.0));
    assert!((chip.iseg_a() - iseg_at(4.5, 10_000.0, 1.85)).abs() < 1e-12);
    assert_eq!(frame_of(&chip), [0; 64]);
}
