//! A sketch that keeps both buses, a PWM, an LED strip, a timer's interrupt and the serial port
//! busy at once.

use super::i2c::{Memory, PADS, Target};
use super::pulses::steady;
use super::run::{MS, on_both_roms, random_steps};
use super::spi::echo;
use super::symbols::{CORE, bursts, bytes};
use super::wired::{Device, US, Wired, wire_split};
use super::{ROMS, chip, flash};
use orbe_espressif::esp32::{Esp32, Tick};

const NETS: [u8; 8] = [21, 22, 18, 19, 23, 5, 4, 25];

fn together(chip: &mut Esp32, step: impl FnMut() -> u64) -> (Wired, Vec<Vec<u8>>) {
    let mut memory = Target::new(PADS, 0x50, Memory::new());
    let mut port = echo([18, 19, 23, 5], 0, &[0x5a]);
    let devices: &mut [&mut dyn Device] = &mut [&mut memory, &mut port];
    let run = wire_split(chip, &NETS, devices, Tick(400 * MS), step);
    (run, port.bytes.got)
}

#[test]
fn two_buses_run_beside_everything_else() {
    on_both_roms(|rom| {
        let (run, got) = together(&mut chip(rom, flash("together"), &NETS), || u64::MAX);
        assert_eq!(run.seen.fault(), None);
        let mut lines: Vec<String> = (0..20)
            .map(|n| format!("round {n}: the quick brown fox jumps over the lazy dog"))
            .collect();
        lines.extend(["SPI: 5120 right, Wire: 320 right", "ticks: 1", "done"].map(Into::into));
        assert_eq!(run.seen.app(), lines, "{}", rom.name);

        let sent: Vec<u8> = (0..256).map(|n: u32| (n * 3 + 1) as u8).collect();
        // CS falls once before the sketch sets it high.
        assert!(got[0].is_empty() && got[1..] == vec![sent; 20]);
        // A quarter of 20 kHz, with no pulse cut or moved.
        let (high, period, count) = steady(&run.seen.edges(25), 110, 400);
        assert_eq!((high, period), (25 * US / 2, 50 * US));
        assert!(count > 5000, "{count}");
        let strip = bursts(&run.seen.edges(4));
        let strip: Vec<_> = strip.iter().map(|burst| bytes(burst, CORE)).collect();
        let frames = (0..20).map(|round| (0..8).flat_map(|n| [n, round, 0x55]).collect());
        assert_eq!(strip, frames.collect::<Vec<Vec<u8>>>());
    });
}

#[test]
fn everything_at_once_is_the_same_in_any_steps() {
    let start = chip(&ROMS[1], flash("together"), &NETS);
    let whole = together(&mut start.clone(), || u64::MAX);
    std::thread::scope(|scope| {
        for seed in 1..=2 {
            let (start, whole) = (&start, &whole);
            scope.spawn(move || {
                let split = together(&mut start.clone(), random_steps(seed));
                assert!(*whole == split, "with steps from seed {seed}");
            });
        }
    });
}
