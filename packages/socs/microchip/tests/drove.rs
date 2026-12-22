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
