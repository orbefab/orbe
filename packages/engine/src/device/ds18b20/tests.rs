use orbe_model::{
    Cx, Device, Draw, Fields, Levels, OneWireTarget, Quantity, Readings, Slot, Time, Value,
};

use super::model::{
    ACTIVE_CURRENT_A, CONV_TIME_PS, COPY_TIME_PS, DEFAULT_CONFIG, DEFAULT_TH, DEFAULT_TL, Ds18b20,
    MIN_SUPPLY_V, POWER_ON_TEMP_LSB, POWER_ON_TEMP_MSB, RELEASE_SUPPLY_V, RESERVED_BYTE_5,
    RESERVED_BYTE_6, RESERVED_BYTE_7, SERIAL_MAX, STANDBY_CURRENT_A, crc8, encode_temperature,
};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

fn world_temp(temp_c: f64) -> Cx {
    Cx::new(Readings::NONE.with(Quantity::Temperature, temp_c))
}

fn powered_dev(serial: u64) -> Ds18b20 {
    let mut dev = Ds18b20::with_serial(serial);
    dev.supply_powered(Levels::from_slice(&[true, true]));
    dev
}

fn write_byte(dev: &mut Ds18b20, cx: &mut Cx, at: &mut Time, byte: u8) {
    for bit in 0..8 {
        assert_eq!(dev.next_slot(), Slot::Write, "bit {bit} of 0x{byte:02X}");
        dev.write_bit(cx, *at, (byte >> bit) & 1 != 0);
        *at = Time::from_ps(at.as_ps() + 70 * US);
    }
}

fn read_byte(dev: &mut Ds18b20, cx: &mut Cx, at: &mut Time) -> u8 {
    let mut out = 0u8;
    for bit in 0..8 {
        let Slot::Read(b) = dev.next_slot() else {
            panic!("expected Read slot at bit {bit}, got {:?}", dev.next_slot());
        };
        if b {
            out |= 1 << bit;
        }
        dev.read_done(cx, *at);
        *at = Time::from_ps(at.as_ps() + 70 * US);
    }
    out
}

fn read_scratchpad(dev: &mut Ds18b20, cx: &mut Cx, at: &mut Time) -> [u8; 9] {
    assert!(dev.reset(cx, *at));
    *at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(dev, cx, at, 0xCC);
    write_byte(dev, cx, at, 0xBE);
    std::array::from_fn(|_| read_byte(dev, cx, at))
}

fn write_scratchpad(dev: &mut Ds18b20, cx: &mut Cx, at: &mut Time, th: u8, tl: u8, cfg: u8) {
    assert!(dev.reset(cx, *at));
    *at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(dev, cx, at, 0xCC);
    write_byte(dev, cx, at, 0x4E);
    write_byte(dev, cx, at, th);
    write_byte(dev, cx, at, tl);
    write_byte(dev, cx, at, cfg);
}

#[test]
fn power_on_scratchpad_layout_and_read_rom_and_power_supply() {
    let mut dev = powered_dev(0xDEAD_BEEF_1234);
    assert_eq!(dev.min_supply_v(), Some(MIN_SUPPLY_V));
    assert_eq!(dev.release_supply_v(), Some(RELEASE_SUPPLY_V));
    assert_eq!(
        dev.draw(),
        Draw {
            amps: STANDBY_CURRENT_A,
            holds_above_v: MIN_SUPPLY_V,
        }
    );

    let mut cx = world_temp(25.0);
    let mut at = Time::from_ps(MS);

    // Read ROM [33h].
    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0x33);
    let rom: [u8; 8] = std::array::from_fn(|_| read_byte(&mut dev, &mut cx, &mut at));
    assert_eq!(rom, dev.rom());
    assert_eq!(rom[0], 0x28);
    assert_eq!(crc8(&rom), 0);

    // Read Power Supply [B4h] directly after Read ROM (Fig. 11 -> Fig. 12).
    write_byte(&mut dev, &mut cx, &mut at, 0xB4);
    assert_eq!(dev.next_slot(), Slot::Read(true));
    dev.read_done(&mut cx, at);

    // Power-on scratchpad layout: +85 C = [0x50, 0x05], TH, TL, 0x7F, 0xFF, 0x0C, 0x10, CRC.
    let sp = read_scratchpad(&mut dev, &mut cx, &mut at);
    assert_eq!(sp[0], POWER_ON_TEMP_LSB);
    assert_eq!(sp[1], POWER_ON_TEMP_MSB);
    assert_eq!(sp[2], DEFAULT_TH);
    assert_eq!(sp[3], DEFAULT_TL);
    assert_eq!(sp[4], DEFAULT_CONFIG);
    assert_eq!(sp[5], RESERVED_BYTE_5);
    assert_eq!(sp[6], RESERVED_BYTE_6);
    assert_eq!(sp[7], RESERVED_BYTE_7);
    assert_eq!(sp[8], crc8(&sp[..8]));
    assert_eq!(crc8(&sp), 0);
    assert_eq!(cx.broken(), None);
}

#[test]
fn table_1_temperatures_clamping_and_resolution_masking() {
    // Maxim DS18B20 Rev 042208 p. 4 Table 1 reference values at 12-bit resolution.
    let cases = [
        (125.0, 0x07D0u16 as i16),
        (85.0, 0x0550u16 as i16),
        (25.0625, 0x0191u16 as i16),
        (10.125, 0x00A2u16 as i16),
        (0.5, 0x0008u16 as i16),
        (0.0, 0x0000u16 as i16),
        (-0.5, 0xFFF8u16 as i16),
        (-10.125, 0xFF5Eu16 as i16),
        (-25.0625, 0xFE6Fu16 as i16),
        (-55.0, 0xFC90u16 as i16),
    ];
    for (temp_c, expected) in cases {
        assert_eq!(encode_temperature(temp_c, 3), expected, "{temp_c} C");
    }

    // Clamping outside -55..+125 C.
    assert_eq!(encode_temperature(-80.0, 3), 0xFC90u16 as i16);
    assert_eq!(encode_temperature(150.0, 3), 0x07D0u16 as i16);

    // Low undefined bits zeroed for 9, 10, 11-bit resolutions (p. 3-4, p. 8 Table 2).
    // 25.4375 C = 407/16:
    //   12-bit: 25.4375 (0x0197)
    //   11-bit: 25.5    (0x0198, bit 0 == 0)
    //   10-bit: 25.5    (0x0198, bits 1..0 == 0)
    //    9-bit: 25.5    (0x0198, bits 2..0 == 0)
    assert_eq!(encode_temperature(25.4375, 3), 0x0197);
    assert_eq!(encode_temperature(25.1875, 2) & 0x0001, 0);
    assert_eq!(encode_temperature(25.1875, 1) & 0x0003, 0);
    assert_eq!(encode_temperature(25.1875, 0) & 0x0007, 0);
    // Negative 9-bit: -10.3 C rounds to -10.5 C (-21 * 8 = -168 = 0xFF58), low 3 bits == 0.
    let neg9 = encode_temperature(-10.3, 0);
    assert_eq!(neg9 & 0x0007, 0);
    assert_eq!(neg9, -168);
}

#[test]
fn every_resolution_conversion_time_draw_and_zeroed_low_bits() {
    let mut dev = powered_dev(42);
    let mut at = Time::from_ps(MS);

    for (res_idx, (cfg, mask, t_conv)) in [
        (0x1F_u8, 0x0007_u16, CONV_TIME_PS[0]),
        (0x3F_u8, 0x0003_u16, CONV_TIME_PS[1]),
        (0x5F_u8, 0x0001_u16, CONV_TIME_PS[2]),
        (0x7F_u8, 0x0000_u16, CONV_TIME_PS[3]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut cx = world_temp(23.1875);
        write_scratchpad(&mut dev, &mut cx, &mut at, DEFAULT_TH, DEFAULT_TL, cfg);
        assert!(dev.reset(&mut cx, at));
        at = Time::from_ps(at.as_ps() + 500 * US);
        write_byte(&mut dev, &mut cx, &mut at, 0xCC);
        // Remember the exact timestamp of the 8th bit of 0x44.
        let mut cmd_at = at;
        for bit in 0..8 {
            dev.write_bit(&mut cx, cmd_at, (0x44 >> bit) & 1 != 0);
            if bit < 7 {
                cmd_at = Time::from_ps(cmd_at.as_ps() + 70 * US);
            }
        }
        let expected_end = Time::from_ps(cmd_at.as_ps() + t_conv);
        at = Time::from_ps(cmd_at.as_ps() + 70 * US);

        // Active draw and busy status poll before conv_end.
        assert_eq!(dev.draw().amps, ACTIVE_CURRENT_A, "res {res_idx}");
        assert_eq!(dev.next_slot(), Slot::Read(false), "busy before conv_end");
        dev.read_done(&mut cx, at);

        // Running up to 1 ps before conv_end does not finish the conversion.
        assert_eq!(
            dev.run_until(&mut cx, Time::from_ps(expected_end.as_ps() - 1)),
            None
        );
        assert_eq!(dev.next_slot(), Slot::Read(false));

        // Running to conv_end stops right at conv_end, finishes, and drops draw to standby.
        let stop = dev.run_until(&mut cx, expected_end).unwrap();
        assert_eq!(stop.at, expected_end);
        assert_eq!(dev.draw().amps, STANDBY_CURRENT_A);
        assert_eq!(dev.next_slot(), Slot::Read(true), "done after conv_end");
        dev.read_done(&mut cx, expected_end);

        at = Time::from_ps(expected_end.as_ps() + 100 * US);
        let sp = read_scratchpad(&mut dev, &mut cx, &mut at);
        let raw = i16::from_le_bytes([sp[0], sp[1]]);
        // Maxim DS18B20 Rev 042208 p. 4 counts 0.0625 °C and leaves the bits below the selected
        // resolution undefined, with no rounding rule. 23.1875 °C is 371 of those counts. The
        // defined bits have to stay within one resolution step of 371. A leftover in the
        // undefined bits still passes, and one defined step further away does not.
        let defined = (raw as u16) & !mask;
        let step = u32::from(mask.wrapping_add(1));
        let distance = (i32::from(defined) - 371).unsigned_abs();
        assert!(
            distance < step,
            "res {res_idx} defined code {defined} is {distance} counts from 371"
        );
        assert_eq!(crc8(&sp), 0);
        assert_eq!(cx.broken(), None);
    }
}

#[test]
fn world_temperature_changing_during_conversion_is_sampled_at_end() {
    let mut dev = powered_dev(5);
    let mut cx = world_temp(20.0);
    let mut at = Time::from_ps(MS);

    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0xCC);
    write_byte(&mut dev, &mut cx, &mut at, 0x44);
    let conv_start = Time::from_ps(at.as_ps() - 70 * US);

    // Run halfway with 20 C.
    let mid = Time::from_ps(conv_start.as_ps() + 300 * MS);
    assert_eq!(dev.run_until(&mut cx, mid), None);

    // World steps to 42.5 C before conversion ends.
    let mut cx_new = world_temp(42.5);
    let end = Time::from_ps(conv_start.as_ps() + CONV_TIME_PS[3]);
    let stop = dev.run_until(&mut cx_new, end).unwrap();
    assert_eq!(stop.at, end);

    at = Time::from_ps(end.as_ps() + 100 * US);
    let sp = read_scratchpad(&mut dev, &mut cx_new, &mut at);
    let raw = i16::from_le_bytes([sp[0], sp[1]]);
    // Maxim DS18B20 Rev 042208 p. 4 Table 1. 42.5 / 0.0625 = 680 = 0x02A8. 20 °C would be 0x0140.
    assert_eq!(raw, 0x02A8);
}

#[test]

fn alarm_flags_and_alarm_search_select_only_flagged_sensor() {
    let mut dev_a = powered_dev(0x0001);
    let mut dev_b = powered_dev(0x0002);
    let mut cx = world_temp(28.0);
    let mut at = Time::from_ps(MS);

    // dev_a: TH = 25 C, TL = 10 C -> 28 C triggers high alarm.
    // dev_b: TH = 40 C, TL = 10 C -> 28 C stays clear.
    write_scratchpad(&mut dev_a, &mut cx, &mut at, 25, 10, 0x1F);
    write_scratchpad(&mut dev_b, &mut cx, &mut at, 40, 10, 0x1F);

    for dev in [&mut dev_a, &mut dev_b] {
        assert!(dev.reset(&mut cx, at));
        at = Time::from_ps(at.as_ps() + 500 * US);
        write_byte(dev, &mut cx, &mut at, 0xCC);
        write_byte(dev, &mut cx, &mut at, 0x44);
    }
    let finish = Time::from_ps(at.as_ps() + CONV_TIME_PS[0] + MS);
    dev_a.run_until(&mut cx, finish).unwrap();
    dev_b.run_until(&mut cx, finish).unwrap();
    assert!(dev_a.alarm());
    assert!(!dev_b.alarm());

    // Alarm Search [ECh]: dev_a participates, dev_b stays deselected.
    at = Time::from_ps(finish.as_ps() + MS);
    assert!(dev_a.reset(&mut cx, at));
    assert!(dev_b.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    for bit in 0..8 {
        let b = (0xEC >> bit) & 1 != 0;
        dev_a.write_bit(&mut cx, at, b);
        dev_b.write_bit(&mut cx, at, b);
        at = Time::from_ps(at.as_ps() + 70 * US);
    }
    assert!(matches!(dev_a.next_slot(), Slot::Read(_)));
    assert_eq!(dev_b.next_slot(), Slot::Ignore);

    // Match ROM [55h] of dev_a's address: dev_b leaves at the first bit of the serial.
    assert!(dev_b.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev_b, &mut cx, &mut at, 0x55);
    write_byte(&mut dev_b, &mut cx, &mut at, 0x28);
    dev_b.write_bit(&mut cx, at, true);
    assert_eq!(dev_b.next_slot(), Slot::Ignore);

    // Negative low-alarm check: TL = -5 C (0xFB), world = -10.5 C -> temp_int = -11 <= -5.
    let mut cx_cold = world_temp(-10.5);
    write_scratchpad(&mut dev_b, &mut cx_cold, &mut at, 40, (-5i8) as u8, 0x1F);
    assert!(dev_b.reset(&mut cx_cold, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev_b, &mut cx_cold, &mut at, 0xCC);
    write_byte(&mut dev_b, &mut cx_cold, &mut at, 0x44);
    dev_b
        .run_until(
            &mut cx_cold,
            Time::from_ps(at.as_ps() + CONV_TIME_PS[0] + MS),
        )
        .unwrap();
    assert!(dev_b.alarm());
}

#[test]
fn eeprom_copy_and_recall_survive_power_loss_while_temperature_resets() {
    let mut dev = powered_dev(123);
    let mut cx = world_temp(30.0);
    let mut at = Time::from_ps(MS);

    // Write TH=35, TL=15, Config=0x3F (10-bit), then Copy Scratchpad [48h].
    write_scratchpad(&mut dev, &mut cx, &mut at, 35, 15, 0x3F);
    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0xCC);
    write_byte(&mut dev, &mut cx, &mut at, 0x48);
    let copy_start = Time::from_ps(at.as_ps() - 70 * US);
    assert_eq!(dev.draw().amps, ACTIVE_CURRENT_A);
    assert_eq!(dev.next_slot(), Slot::Read(false));

    let copy_end = Time::from_ps(copy_start.as_ps() + COPY_TIME_PS);
    let stop = dev.run_until(&mut cx, copy_end).unwrap();
    assert_eq!(stop.at, copy_end);
    assert_eq!(dev.draw().amps, STANDBY_CURRENT_A);
    assert_eq!(dev.next_slot(), Slot::Read(true));

    // Overwrite scratchpad without copying, then Recall E2 [B8h] -> restores EEPROM values.
    at = Time::from_ps(copy_end.as_ps() + MS);
    write_scratchpad(&mut dev, &mut cx, &mut at, 99, 1, 0x7F);
    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0xCC);
    write_byte(&mut dev, &mut cx, &mut at, 0xB8);
    assert_eq!(dev.next_slot(), Slot::Read(true), "Recall E2 reports done");
    dev.read_done(&mut cx, at);
    let sp = read_scratchpad(&mut dev, &mut cx, &mut at);
    assert_eq!([sp[2], sp[3], sp[4]], [35, 15, 0x3F]);

    // Run a conversion so temperature != +85 C, then start another conversion and drop power.
    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0xCC);
    write_byte(&mut dev, &mut cx, &mut at, 0x44);
    let done = Time::from_ps(at.as_ps() + CONV_TIME_PS[1] + MS);
    dev.run_until(&mut cx, done).unwrap();
    // 30 °C at 10-bit resolution is 480 counts of 0.0625 °C, low bits already clear (0x01E0).
    assert_eq!(
        i16::from_le_bytes([dev.scratchpad()[0], dev.scratchpad()[1]]),
        0x01E0
    );

    // Start a second conversion, then release supply -> aborts conversion, resets temp to +85 C,
    // reloads TH/TL/Config from EEPROM.
    at = Time::from_ps(done.as_ps() + MS);
    assert!(dev.reset(&mut cx, at));
    at = Time::from_ps(at.as_ps() + 500 * US);
    write_byte(&mut dev, &mut cx, &mut at, 0xCC);
    write_byte(&mut dev, &mut cx, &mut at, 0x44);
    dev.supply_released();
    assert_eq!(dev.released_draw(), Draw::NONE);
    assert_eq!(dev.draw().amps, STANDBY_CURRENT_A);
    assert_eq!(
        dev.run_until(&mut cx, Time::from_ps(at.as_ps() + 2 * CONV_TIME_PS[3])),
        None,
        "aborted conversion must not complete"
    );

    // Re-power -> +85 C temp, EEPROM TH/TL/Config preserved.
    dev.supply_powered(Levels::from_slice(&[true, true]));
    at = Time::from_ps(at.as_ps() + 5 * MS);
    let sp = read_scratchpad(&mut dev, &mut cx, &mut at);
    assert_eq!([sp[0], sp[1]], [POWER_ON_TEMP_LSB, POWER_ON_TEMP_MSB]);
    assert_eq!([sp[2], sp[3], sp[4]], [35, 15, 0x3F]);
    assert_eq!(crc8(&sp), 0);
}

#[test]
fn parasite_power_warns_only_when_vdd_is_at_or_below_unpowered_floor() {
    let mut dev = Ds18b20::new(&Fields::new(&[("serial", Value::Int(1))])).unwrap();
    let mut cx = world_temp(25.0);

    // VDD <= 0.1 V (vdd_present == false) + 1-Wire reset -> no presence, warns parasite_power.
    dev.input(&mut cx, Time::ZERO, Levels::from_slice(&[true, false]));
    assert!(!dev.reset(&mut cx, Time::from_ps(MS)));
    assert_eq!(
        cx.first_unmodeled(),
        Some(("parasite_power", Time::from_ps(MS)))
    );
    assert_eq!(cx.broken(), None);

    // 0.1 V < VDD < 3.0 V (vdd_present == true, powered == false) -> no presence, no parasite warning.
    let mut cx_low = world_temp(25.0);
    dev.input(
        &mut cx_low,
        Time::from_ps(2 * MS),
        Levels::from_slice(&[true, true]),
    );
    assert!(!dev.reset(&mut cx_low, Time::from_ps(3 * MS)));
    assert_eq!(cx_low.broken(), None);
    assert_eq!(cx_low.first_unmodeled(), None);

    // Out-of-range serial param is refused.
    assert!(Ds18b20::new(&Fields::new(&[("serial", Value::Int(-1))])).is_err());
    assert!(
        Ds18b20::new(&Fields::new(&[(
            "serial",
            Value::Int((SERIAL_MAX + 1) as i64)
        )]))
        .is_err()
    );
}
