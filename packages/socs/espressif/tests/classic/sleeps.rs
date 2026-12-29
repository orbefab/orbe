//! Deep and light sleep: what wakes the chip, what it keeps and what its pins do meanwhile.

use super::run::{Frame, Input, MS, Seen, on_both_roms, run, split_from};
use super::{ROMS, Rom, chip, flash};
use orbe_espressif::esp32::{Esp32, Halt, PadDrive, Tick};

const UART0: Frame = Frame {
    baud: 115_200,
    bits: 8,
    parity: false,
};
/// The nets: UART0's input, two pads that wake the chip, and the pads the sketch drives or pulls.
const NETS: [u8; 9] = [3, 4, 18, 19, 25, 26, 27, 32, 33];

/// The naps sketch once it has said why it started, with GPIO4 and GPIO33 low.
fn awake(rom: &Rom) -> Esp32 {
    let mut booted = chip(rom, flash("naps"), &NETS);
    let low = [(Tick(1), 4, false), (Tick(1), 33, false)];
    let ready = run(&mut booted, &low, Tick(200 * MS));
    let first = "boot 1, start 1, reset 1, cause 0, ext1 0, stubs 0, clock 5 ms";
    assert_eq!(ready.app(), [first], "{}", rom.name);
    booted
}

/// What follows `letter`, with GPIO33 high from 1.5 s on and GPIO4 from 1.6 s.
fn heard(letter: u8) -> Vec<Input> {
    let mut inputs = UART0.send(3, Tick(210 * MS), &[letter]);
    inputs.extend([(Tick(1500 * MS), 33, true), (Tick(1600 * MS), 4, true)]);
    inputs
}

fn nap(awake: &Esp32, letter: u8, ms: u64) -> Seen {
    run(&mut awake.clone(), &heard(letter), Tick(ms * MS))
}

/// What `pad` did, each with its time in ms.
fn drives(seen: &Seen, pad: u8) -> Vec<(u64, PadDrive)> {
    let changes = seen.halts.iter().filter_map(|halt| match halt {
        Halt::Change(change) if change.pad == pad => Some((change.at.0 / MS, change.drive)),
        _ => None,
    });
    changes.collect()
}

/// Each wake runs the ROM and the bootloader. RTC memory counts on and the clock goes on, while
/// ordinary memory starts over. GPIO33 alone wakes `ext1` with one pad high, and both pads low
/// wake it at once with all of them low.
#[test]
fn each_source_wakes_the_chip_from_a_deep_sleep_with_its_cause() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        for (letter, cause, ext1, stubs, clock) in [
            (b't', 4, "0", 0, 1158),
            (b's', 4, "0", 1, 358),
            (b'0', 2, "0", 0, 1447),
            (b'a', 3, "200000000", 0, 1447),
            (b'l', 3, "200000010", 0, 160),
        ] {
            let seen = nap(&awake, letter, 2000);
            let name = format!("{}, {}", rom.name, char::from(letter));
            assert_eq!(seen.fault(), None, "{name}");
            assert_eq!(seen.causes(), ["0x5 (DEEPSLEEP_RESET)"], "{name}");
            let says = format!(
                "boot 2, start 1, reset 8, cause {cause}, ext1 {ext1}, stubs {stubs}, clock {clock} ms"
            );
            assert_eq!(seen.app(), [says], "{name}");
        }
        let seen = nap(&awake, b'z', 5000);
        assert_eq!((seen.fault(), seen.text(0)), (None, String::new()));
    });
}

/// The sketch holds its wake pins as inputs before it sets up the sleep, as ESPHome does. Each still
/// follows its net, for `digitalRead` as for a wake.
#[test]
fn a_held_pin_wakes_the_chip() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        let seen = |letter: u8| {
            let mut inputs = UART0.send(3, Tick(210 * MS), &[b'k', letter]);
            inputs.extend(heard(letter).into_iter().filter(|&(_, pad, _)| pad != 3));
            inputs.push((Tick(205 * MS), 18, true));
            inputs.extend(UART0.send(3, Tick(1700 * MS), b"v"));
            let seen = run(&mut awake.clone(), &inputs, Tick(2000 * MS));
            assert_eq!(seen.fault(), None, "{}, {}", rom.name, char::from(letter));
            seen
        };
        for (letter, cause, ext1) in [
            (b'0', 2, "0"),
            (b'a', 3, "200000000"),
            (b'l', 3, "200000010"),
        ] {
            let app = seen(letter).app();
            let woke = format!("reset 8, cause {cause}, ext1 {ext1}, ");
            assert!(app[0].contains(&woke), "{}: {app:?}", rom.name);
        }
        for (letter, cause) in [(b'E', 2), (b'X', 3), (b'G', 7)] {
            let text = seen(letter).text(0);
            let woke = format!("light\r\n0, cause {cause}, ");
            assert!(text.contains(&woke), "{}: {text}", rom.name);
        }
        let text = seen(b'v').text(0);
        assert_eq!(text, "k done\nGPIO33 0\nv done\nGPIO33 1\nv done\n");
    });
}

/// IDF times the sleep by a calibration over 10 cycles of the slow clock, which reads 0.025% short,
/// so the hour ends 0.9 s late.
#[test]
fn an_hour_asleep_passes_at_once() {
    let awake = awake(&ROMS[1]);
    let seen = nap(&awake, b'T', 3_602_000);
    assert_eq!(seen.fault(), None);
    let says = "boot 2, start 1, reset 8, cause 4, ext1 0, stubs 0, clock 3600158 ms";
    assert_eq!(seen.app(), [says]);
}

/// The sketch goes on after the call, with its clocks past the sleep. Its pins wake it by the
/// level each asks for.
#[test]
fn each_source_wakes_the_chip_from_a_light_sleep_where_it_stood() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        for (letter, cause, ext1, ms) in [
            (b'L', 4, "0", 500),
            (b'E', 2, "0", 1290),
            (b'X', 3, "200000000", 1290),
            (b'G', 7, "0", 1390),
        ] {
            let mut inputs = heard(letter);
            inputs.push((Tick(205 * MS), 18, true));
            let seen = run(&mut awake.clone(), &inputs, Tick(2000 * MS));
            let letter = char::from(letter);
            let name = format!("{}, {letter}", rom.name);
            assert_eq!(seen.fault(), None, "{name}");
            let says = format!(
                "light\r\n0, cause {cause}, ext1 {ext1}, {ms} ms, clock {ms} ms\n{letter} done\n"
            );
            assert_eq!(seen.text(0), says, "{name}");
        }
    });
}

/// With `gpio_deep_sleep_hold_en` GPIO18, which is held, stays high through the sleep and the
/// restart until the sketch lets it go, and IDF isolates GPIO19 before it sleeps. With no such
/// call both digital pins let go. An RTC pin keeps its level by its own hold alone.
#[test]
fn a_held_pin_keeps_its_level_through_a_deep_sleep() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        for (letter, digital) in [(b'h', true), (b'o', false)] {
            let mut inputs = heard(letter);
            inputs.extend(UART0.send(3, Tick(1700 * MS), b"H"));
            let seen = run(&mut awake.clone(), &inputs, Tick(1800 * MS));
            assert_eq!(seen.fault(), None, "{}", rom.name);
            assert_eq!(seen.causes(), ["0x5 (DEEPSLEEP_RESET)"]);
            let on = [(211, PadDrive::Low), (211, PadDrive::High)];
            let off = [&on[..], &[(211, PadDrive::Off)]].concat();
            let held = [&on[..], &[(1700, PadDrive::Low)]].concat();
            let lost = [&off[..], &[(1700, PadDrive::Low)]].concat();
            assert_eq!(drives(&seen, 18), if digital { held } else { lost });
            assert_eq!(drives(&seen, 19), off);
            let rtc = [&on[..], &[(1700, PadDrive::Off)]].concat();
            assert_eq!(drives(&seen, 25), rtc);
            assert_eq!(drives(&seen, 26), off);
        }
        let seen = nap(&awake, b'r', 1000);
        let on = [(211, PadDrive::Low), (211, PadDrive::High)];
        assert_eq!(drives(&seen, 27), on, "an RTC output");
        assert_eq!(drives(&seen, 32), [(211, PadDrive::PullUp)]);
    });
}

#[test]
fn a_source_no_model_has_names_itself() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        for (letter, part) in [
            (b'u', "a wake from sleep by the ULP coprocessor"),
            (b'R', "a wake from sleep by a UART"),
        ] {
            let fault = nap(&awake, letter, 1000).fault().expect(part);
            assert!(fault.contains(part), "{part}: {fault}");
        }
    });
}

/// A run through a sleep is the same again, in random steps, and on from a copy made while the
/// chip sleeps, also one put back over a chip that has since woken.
#[test]
fn a_sleep_is_the_same_run_again_in_steps_and_from_a_copy() {
    on_both_roms(|rom| {
        let awake = awake(rom);
        for letter in *b"tX" {
            let inputs = heard(letter);
            let whole = split_from(&awake, "naps", &inputs, 1800);
            let (before, after): (Vec<_>, Vec<_>) =
                inputs.iter().partition(|&&(at, ..)| at < Tick(700 * MS));
            let mut asleep = awake.clone();
            run(&mut asleep, &before, Tick(700 * MS));
            let mut ahead = asleep.clone();
            let rest = run(&mut ahead, &after, Tick(1800 * MS));
            assert!(whole.halts.ends_with(&rest.halts), "a copy");
            assert_eq!(whole.end, rest.end);
            assert!(whole.sent[0].ends_with(&rest.sent[0]));
            ahead.clone_from(&asleep);
            assert!(run(&mut ahead, &after, Tick(1800 * MS)) == rest, "put back");
        }
    });
}
