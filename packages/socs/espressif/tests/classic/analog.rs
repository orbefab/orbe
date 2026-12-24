//! What stock sketches read from the analog pads of the classic ESP32.

use super::run::{MS, on_both_roms, sketch, split, volts};
use orbe_espressif::esp32::{Halt, TICK_HZ, Tick};

/// GPIO5, whose LED the knob dims, and every pad the ADC reads, in the sketch's order.
const PADS: [u8; 19] = [
    5, 36, 37, 38, 39, 32, 33, 34, 35, 4, 0, 2, 15, 13, 12, 14, 27, 25, 26,
];
const KNOB: u8 = 34;

/// The numbers of a line.
fn numbers(line: &str) -> Vec<u32> {
    let words = line.split(|at: char| !at.is_ascii_digit());
    words.filter_map(|word| word.parse().ok()).collect()
}

#[test]
fn every_analog_pin_reads_its_voltage() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "analog", &PADS, &[], 900);
        let app = seen.app();
        for (line, &pin) in app.iter().zip(&PADS[1..]) {
            let [read, code, mv] = numbers(line)[..] else {
                panic!("{line}");
            };
            assert_eq!(read, u32::from(pin));
            match pin {
                // Under the line's 142 mV and over the table's 3134.
                36 | 37 => assert_eq!([code, mv], [0, 142], "{line}"),
                39 => assert_eq!([code, mv], [4095, 3134], "{line}"),
                KNOB => {}
                _ => {
                    let volts = (volts(Tick(0), pin) * 1000.0).round() as u32;
                    assert!(mv.abs_diff(volts) <= 1, "{line}");
                }
            }
        }
        assert_eq!(
            app[18..],
            [
                "step 0 of 33: 2656, 700 mV",
                "step 0 of 26: 3569, 900 mV",
                "step 1 of 33: 1991, 700 mV",
                "step 1 of 26: 2672, 900 mV",
                "step 2 of 33: 1372, 700 mV",
                "step 2 of 26: 1873, 900 mV",
                "step 3 of 33: 693, 700 mV",
                "step 3 of 26: 956, 900 mV",
                "9 bits: 86, 696 mV",
                "10 bits: 173, 699 mV",
                "11 bits: 346, 699 mV",
                "12 bits: 693, 700 mV",
                // The converter has 12 and Arduino shifts the rest in.
                "13 bits: 1386, 700 mV",
                "no ADC there: 0",
                &app[32],
                "knob",
            ]
        );

        // The LED's duty is the knob's code over 16, read up to one period and one `delay` before.
        let edges = seen.edges(5);
        let pulses = edges.windows(2).filter(|pair| pair[0].1);
        let mut count = 0;
        for pair in pulses {
            let code = |at: u64| {
                let mv = volts(Tick(at), KNOB) * 1000.0;
                (mv - 142.0) / (1100.0 * 196_602.0 / 4096.0 / 65_536.0)
            };
            let rise = pair[0].0.0;
            if !(200 * MS..700 * MS).contains(&rise) {
                continue;
            }
            let duty = (pair[1].0.0 - rise) as f64 * 256_000.0 / TICK_HZ as f64;
            let least = code(rise - 8 * MS) / 16.0 - 1.1;
            assert!((least..=code(rise) / 16.0 + 0.1).contains(&duty), "{duty}");
            count += 1;
        }
        assert!(count > 490, "{count}");
    });
}

#[test]
fn a_run_that_reads_pins_is_the_same_however_it_is_split() {
    split("analog", &PADS, &[], 200);
}

#[test]
fn the_run_halts_at_a_conversion_until_it_has_its_voltage() {
    use super::{ROMS, chip, flash};
    let mut chip = chip(&ROMS[1], flash("analog"), &PADS);
    let end = Tick(200 * MS);
    let first = std::iter::from_fn(|| chip.run_until(end)).find_map(|halt| match halt {
        Halt::Sample(at, pad) => Some((at, pad)),
        _ => None,
    });
    let (at, pad) = first.expect("a conversion");
    assert_eq!(pad, 36);
    assert_eq!(chip.run_until(end), Some(Halt::Sample(at, pad)));
    chip.sample(pad, 1.0);
    let next = chip.run_until(end);
    assert!(
        matches!(next, Some(Halt::Sample(later, 36)) if later > at),
        "{next:?}"
    );
}
