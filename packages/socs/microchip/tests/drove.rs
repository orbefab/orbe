//! What [`Mcu::drove`] keeps: each output the sketch drove at any stop, however briefly, without
//! the `SS` pin the SPI master needs held. And what [`Mcu::drove_since_reset`] drops at a reset.

use crate::common::{cbi, ldi, out, sbi, spin, sts};

use orbe_mcu::Mcu;
use orbe_microchip::{Bootloader, Bridge, FuseBytes, Pad, Port, port_index};
use orbe_model::{Drive, Time};

const DDRB_IO: u16 = 0x04;
const PORTB_IO: u16 = 0x05;
const SPCR_IO: u16 = 0x2C;
/// `SPE | MSTR`.
const MASTER: u16 = 1 << 6 | 1 << 4;

/// The port B bits a sketch of `words` drove, and those it drives at the end.
fn drove(words: &[u16]) -> (Vec<u8>, Vec<u8>) {
    let flash: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let fuses = FuseBytes {
        low: 0xFF,
        high: 0xDE,
        extended: 0xFD,
    };
    let mut bridge = Bridge::new(16_000_000, fuses, Bootloader::None, &flash);
    bridge.power_on();
    while bridge.run_until(Time::from_ps(100_000_000_000)).is_some() {}
    assert!(bridge.started());
    let bits = |on: &dyn Fn(usize) -> bool| {
        (0..6)
            .filter(|&bit| on(port_index(Pad::Port(Port::B, bit))))
            .collect()
    };
    let now = bits(&|k| matches!(bridge.drive()[k], Drive::High | Drive::Low));
    (bits(&|k| bridge.drove(k)), now)
}

/// PB0 is an output for two cycles and an input from then on. PB1 only pulls up.
#[test]
fn a_brief_drive_counts_and_a_pull_does_not() {
    let words = [sbi(PORTB_IO, 1), sbi(DDRB_IO, 0), cbi(DDRB_IO, 0), spin()];
    assert_eq!(drove(&words), (vec![0], vec![]));
}

/// `SPI.begin()` drives `SS` high and never moves it. A sketch that selects its target with
/// `SS` moves it while the master runs.
#[test]
fn a_held_ss_is_not_the_sketchs_and_a_moved_one_is() {
    let begin = [
        sbi(PORTB_IO, 2),
        sbi(DDRB_IO, 2),
        ldi(16, MASTER),
        out(16, SPCR_IO),
    ];
    let held = [begin.as_slice(), &[spin()]].concat();
    assert_eq!(drove(&held), (vec![], vec![2]));
    let moved = [begin.as_slice(), &[cbi(PORTB_IO, 2), spin()]].concat();
    assert_eq!(drove(&moved), (vec![2], vec![2]));
    let no_spi = [sbi(PORTB_IO, 2), sbi(DDRB_IO, 2), spin()];
    assert_eq!(drove(&no_spi), (vec![2], vec![2]));
}

/// A sketch that drives `SS` low before it turns the master on, or after it turns it off, uses
/// the pin for itself. One that takes it low while the master runs only holds it. As
/// `SPI.begin()` does, the sketch makes `SCK` an output once the master is on.
#[test]
fn ss_driven_while_the_master_is_off_is_the_sketchs() {
    let on = [ldi(16, MASTER), out(16, SPCR_IO), sbi(DDRB_IO, 5)];
    let begin = [&[sbi(PORTB_IO, 2), sbi(DDRB_IO, 2)], on.as_slice()].concat();
    let end = [ldi(16, 0), out(16, SPCR_IO)];
    let low = [sbi(DDRB_IO, 2)];
    let blink = [sbi(DDRB_IO, 2), sbi(PORTB_IO, 2)];
    let ss = |parts: &[&[u16]]| {
        let (drove, _) = drove(&[parts.concat(), vec![spin()]].concat());
        drove.contains(&2)
    };
    assert!(ss(&[&low, &on]));
    assert!(ss(&[&blink, &begin]));
    assert!(ss(&[&begin, &end, &[cbi(PORTB_IO, 2)]]));
    assert!(!ss(&[&begin, &end]));
    assert!(!ss(&[&on, &low]));
    assert!(!ss(&[&on, &low, &end]));
}

const MS: u64 = 1_000_000_000;
const WDTCSR: u16 = 0x60;
/// `WDCE | WDE`, then `WDE` alone, a reset after 16 ms (Table 11-2).
const WATCHDOG: [u16; 2] = [0x18, 0x08];

/// A chip on the fuses of an Uno, which starts 66 ms after a reset, running `words`, with its
/// power, brown-out and `RESET` watches high.
fn powered(bootloader: Bootloader, words: &[u16]) -> (Bridge, Vec<bool>) {
    let flash: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let high = if bootloader == Bootloader::None {
        0xDF
    } else {
        0xDE
    };
    let fuses = FuseBytes {
        low: 0xFF,
        high,
        extended: 0xFD,
    };
    let mut bridge = Bridge::new(16_000_000, fuses, bootloader, &flash);
    bridge.power_on();
    let mut levels = vec![false; orbe_microchip::PORT_PINS.len() + 2];
    levels[port_index(Pad::Port(Port::C, 6))] = true;
    levels[BROWN_OUT] = true;
    levels[POWER] = true;
    bridge.input(Time::ZERO, &levels);
    (bridge, levels)
}

const BROWN_OUT: usize = orbe_microchip::PORT_PINS.len();
const POWER: usize = BROWN_OUT + 1;

fn run_to(bridge: &mut Bridge, ms: u64) {
    while bridge.run_until(Time::from_ps(ms * MS)).is_some() {}
}

/// Port B's bits driven now, in the whole run, and since the last reset.
fn bits(bridge: &Bridge) -> [Vec<u8>; 3] {
    let of = |on: &dyn Fn(usize) -> bool| {
        (0..6)
            .filter(|&bit| on(port_index(Pad::Port(Port::B, bit))))
            .collect()
    };
    [
        of(&|k| matches!(bridge.drive()[k], Drive::High | Drive::Low)),
        of(&|k| bridge.drove(k)),
        of(&|k| bridge.drove_since_reset(k)),
    ]
}

/// Whatever resets the chip, what the sketch drove since then starts over, and what it drove in
/// the whole run stays.
#[test]
fn what_the_sketch_drove_since_a_reset_starts_over_at_each_kind() {
    let reset = port_index(Pad::Port(Port::C, 6));
    for bootloader in [Bootloader::None, Bootloader::Optiboot] {
        for watch in [reset, BROWN_OUT, POWER] {
            if watch == reset && bootloader == Bootloader::Optiboot {
                continue;
            }
            let (mut bridge, mut levels) = powered(bootloader, &[sbi(DDRB_IO, 1), spin()]);
            run_to(&mut bridge, 60);
            assert_eq!(bits(&bridge), [vec![], vec![], vec![]]);
            run_to(&mut bridge, 70);
            assert_eq!(bits(&bridge), [vec![1], vec![1], vec![1]]);
            for (ms, high) in [(70, false), (71, true)] {
                levels[watch] = high;
                bridge.input(Time::from_ps(ms * MS), &levels);
                run_to(&mut bridge, ms + 1);
                assert_eq!(
                    bits(&bridge),
                    [vec![], vec![1], vec![]],
                    "{bootloader:?} {watch}"
                );
            }
            run_to(&mut bridge, 140);
            assert_eq!(bits(&bridge), [vec![1], vec![1], vec![1]]);
        }
        let mut words = vec![sbi(DDRB_IO, 1)];
        for value in WATCHDOG {
            words.push(ldi(16, value));
            words.extend(sts(16, WDTCSR));
        }
        words.push(spin());
        let (mut bridge, _) = powered(bootloader, &words);
        run_to(&mut bridge, 70);
        assert_eq!(bits(&bridge), [vec![1], vec![1], vec![1]]);
        run_to(&mut bridge, 100);
        assert_eq!(bits(&bridge), [vec![], vec![1], vec![]], "{bootloader:?}");
        run_to(&mut bridge, 150);
        assert_eq!(bits(&bridge), [vec![1], vec![1], vec![1]]);
    }
}

/// After a reset from `RESET`, Optiboot blinks `PB5` for 0.4 s and waits out its 1 s watchdog.
/// The sketch, which never drives `PB5`, drove it neither in the run nor since the reset.
#[test]
fn what_optiboot_drives_after_a_reset_is_not_the_sketchs() {
    let (mut bridge, mut levels) = powered(Bootloader::Optiboot, &[sbi(DDRB_IO, 1), spin()]);
    let reset = port_index(Pad::Port(Port::C, 6));
    run_to(&mut bridge, 70);
    for (ms, high) in [(70, false), (71, true)] {
        levels[reset] = high;
        bridge.input(Time::from_ps(ms * MS), &levels);
        run_to(&mut bridge, ms + 1);
    }
    run_to(&mut bridge, 300);
    assert_eq!(bits(&bridge), [vec![5], vec![1], vec![]]);
    run_to(&mut bridge, 1_700);
    assert_eq!(bits(&bridge), [vec![1], vec![1], vec![1]]);
}
