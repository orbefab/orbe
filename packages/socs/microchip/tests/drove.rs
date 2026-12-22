//! What [`Mcu::drove`] keeps: each output the sketch drove at any stop, however briefly, without
//! the `SS` pin the SPI master needs held.

use crate::common::{cbi, ldi, out, sbi, spin};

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
