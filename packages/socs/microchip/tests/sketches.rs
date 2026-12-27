//! The compiled sketches in `packages/engine/tests/firmware/sketch` and the Blocks' `firmware`,
//! built by `packages/engine/scripts/sketches.sh` against the standard AVR runtime for an
//! ATmega328P at 16 MHz.
//!
//! Each expected time comes from the runtime's own setup. Its `init()` runs Timer0 in fast PWM
//! at /64, so Timer0 overflows every 256 * 64 cycles. The overflow ISR adds 1 ms to `millis()`
//! and 3/125 ms to a fraction it carries, and `micros()` counts Timer0 ticks of 4 us. Timer1
//! runs 8-bit phase-correct PWM at /64. `HardwareSerial::begin` sets `U2X0` and
//! `UBRR0 = (F_CPU / 4 / baud - 1) / 2`, so a bit is 8 * (UBRR0 + 1) cycles (Table 20-1).
//!
//! These tests catch a wrong timer, prescaler, `millis()` or baud, which moves an edge by
//! hundreds to thousands of cycles. The serial tests also check frame spacing to the cycle. An
//! interrupt entry one cycle late moves edges a few dozen cycles and stays inside the timing
//! windows. The cycle-exact tests in `src/irq.rs`, `oc_pin`, `system`, `timeline`, `timers`
//! and `timing` catch that.

use orbe_microchip::{Cpu, Level, parse_hex};

const F_CPU: u64 = 16_000_000;
const MS: u64 = F_CPU / 1000;
const T0_OVERFLOW: u64 = 256 * 64;
/// One Timer0 tick. `micros()`, which `delay()` polls, moves in these steps.
const T0_TICK: u64 = 64;
/// What follows a timer event before the pin moves: the overflow ISR, a pass of `loop()`, and a
/// `digitalWrite`. A wrong `millis()` or `delay()` moves an edge by a millisecond or more. A
/// check that counts from cycle 0 also spends part of it on the start-up before Timer0 runs.
const SLACK: u64 = 512;

const PB0: u32 = 0;
const PB5: u32 = 5;
const PD1: u32 = 17;

/// An engine test sketch's image.
fn sketch(name: &str) -> String {
    format!("packages/engine/tests/firmware/sketch/{name}.hex")
}

/// The image at `path`, from the repository root.
fn load(path: &str) -> Cpu {
    let path = format!("{}/../../../{path}", env!("CARGO_MANIFEST_DIR"));
    let image = parse_hex(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut cpu = Cpu::new();
    cpu.load_flash(&image);
    cpu
}

/// Runs to `limit` and returns `pin`'s reports as `(cycle, high)`.
fn edges(cpu: &mut Cpu, pin: u32, limit: u64) -> Vec<(u64, bool)> {
    let mut edges = Vec::new();
    while cpu.cycles() < limit {
        cpu.run_until((cpu.cycles() + 1_000_000).min(limit));
        edges.extend(
            std::iter::from_fn(|| cpu.take_pin())
                .filter(|report| report.pin == pin)
                .map(|report| (report.cycle, report.level == Level::High)),
        );
    }
    assert_eq!(cpu.pin_overflow(), 0);
    edges
}

/// The first Timer0 overflow at which `millis()` reaches `ms`.
fn overflow_reaching(ms: u64) -> u64 {
    (0..).find(|&n| n + 3 * n / 125 >= ms).unwrap()
}

fn bit_cycles(baud: u64) -> u64 {
    let ubrr = (F_CPU / 4 / baud - 1) / 2;
    8 * (ubrr + 1)
}

/// The 8N1 frames on TXD that end by `end`, as `(start cycle, byte)`, sampled at the middle of
/// each bit.
fn decode_txd(edges: &[(u64, bool)], bit: u64, end: u64) -> Vec<(u64, u8)> {
    let level_at = |at: u64| {
        let index = edges.partition_point(|&(cycle, _)| cycle <= at);
        index > 0 && edges[index - 1].1
    };
    let mut frames = Vec::new();
    let mut from = 0;
    loop {
        let next = edges.partition_point(|&(cycle, _)| cycle < from);
        let Some(&(start, _)) = edges[next..].iter().find(|&&(_, high)| !high) else {
            break;
        };
        if start + 10 * bit > end {
            break;
        }
        let mid = |k: u64| start + k * bit + bit / 2;
        let byte = (0..8).fold(0u8, |byte, k| byte | u8::from(level_at(mid(k + 1))) << k);
        assert!(level_at(mid(9)), "stop bit of the frame at {start}");
        frames.push((start, byte));
        from = start + 10 * bit;
    }
    frames
}

fn text(frames: &[(u64, u8)]) -> String {
    frames.iter().map(|&(_, byte)| char::from(byte)).collect()
}

/// Every frame starts as the one before it ends.
fn assert_back_to_back(frames: &[(u64, u8)], bit: u64) {
    for pair in frames.windows(2) {
        assert_eq!(pair[1].0 - pair[0].0, 10 * bit, "frame at {}", pair[0].0);
    }
}

#[test]
fn blink_holds_each_level_for_delay_1000() {
    let mut cpu = load(&sketch("blink"));
    // 10 ms past the second hold, so its closing edge lands inside the run.
    let edges = edges(&mut cpu, PB5, 2 * 1000 * MS + 10 * MS);
    let levels: Vec<bool> = edges.iter().map(|&(_, high)| high).collect();
    assert_eq!(levels, [false, true, false, true], "{edges:?}");
    for pair in edges[1..].windows(2) {
        let held = pair[1].0 - pair[0].0;
        assert!(
            (1000 * MS - T0_TICK..1000 * MS + SLACK).contains(&held),
            "held {held} cycles from {}",
            pair[0].0
        );
    }
}

#[test]
fn blink_without_delay_toggles_as_millis_passes_each_second() {
    let mut cpu = load(&sketch("blink_without_delay"));
    let limit = overflow_reaching(3000) * T0_OVERFLOW + SLACK;
    let edges = edges(&mut cpu, PB5, limit);
    let levels: Vec<bool> = edges.iter().map(|&(_, high)| high).collect();
    assert_eq!(levels, [false, true, false, true], "{edges:?}");
    for (second, &(cycle, _)) in (1..).zip(&edges[1..]) {
        let overflow = overflow_reaching(1000 * second) * T0_OVERFLOW;
        assert!(
            (overflow - T0_TICK..overflow + SLACK).contains(&cycle),
            "toggle {second} at {cycle}, millis() reaches it at {overflow}"
        );
    }
}

#[test]
fn serial_counter_prints_each_count_at_115200_baud() {
    let bit = bit_cycles(115_200);
    assert_eq!(bit, 136);
    let mut cpu = load(&sketch("serial_counter"));
    let frames = decode_txd(&edges(&mut cpu, PD1, 500 * MS), bit, cpu.cycles());
    assert_back_to_back(&frames, bit);
    let text = text(&frames);
    let want: String = (0..1300).map(|n| format!("{n}\r\n")).collect();
    assert!(text.contains("\r\n1000\r\n"), "{} bytes", text.len());
    assert_eq!(text, want[..text.len()]);
}

/// `tone(8, 440, 500)` picks the smallest Timer2 prescaler that fits `F_CPU / 440 / 2 - 1` in
/// `OCR2A`, which is /128 with `OCR2A = 141`, and toggles the pin in the compare ISR
/// `2 * 440 * 500 / 1000 = 440` times. The ISR toggles late by its latency, which the Timer0
/// overflow ISR can stretch, but a wrong `OCR2A` or prescaler would move every toggle a Timer2
/// tick further off the grid. `tone()` keeps `TCNT2` as it is, so the next call's first toggle
/// is within one period of the call.
///
/// `init()` starts Timer2 with `TCNT2` and `OCR2A` both 0, and no write blocks that match
/// (§15.5.2), so `OCF2A` rises as `TCNT2` leaves 0 on its first clock (Figure 15-10). `tone()`
/// does not clear it, so the first toggle is the ISR that `OCIE2A` lets in at once, under one
/// half period before the grid of the other 439.
#[test]
fn tone_plays_440_toggles_of_440_hz_once_a_second() {
    const HALF: u64 = 142 * 128;
    const LATENCY: u64 = 128;
    let mut cpu = load(&sketch("tone"));
    let edges = edges(&mut cpu, PB0, 1000 * MS + 10 * MS);
    assert!(!edges[0].1, "pinMode drives the pin low");
    let burst: Vec<(u64, bool)> = edges[1..]
        .iter()
        .copied()
        .take_while(|&(cycle, _)| cycle < 600 * MS)
        .collect();
    assert_eq!(burst.len(), 440);
    let call = burst[0].0;
    let grid = burst[1].0;
    assert!(grid - call < HALF, "the pending flag toggles at the call");
    for (k, &(cycle, high)) in (0..).zip(&burst) {
        assert_eq!(high, k % 2 == 0);
        if k == 0 {
            continue;
        }
        let late = cycle.abs_diff(grid + (k - 1) * HALF);
        assert!(late < LATENCY, "toggle {k} is {late} cycles off the grid");
    }
    let first = call;
    assert!(edges.len() > 441, "no second tone in {} edges", edges.len());
    let next = edges[441].0;
    assert!(
        (1000 * MS - 2 * HALF..1000 * MS + 2 * HALF).contains(&(next - first)),
        "the next tone starts {} cycles after the first",
        next - first
    );
}

/// A host that asks for one pin alone skips each load of `PINx` that can tell nothing new of it,
/// and still gets the cycle a host that asks for every pin gets, on each Block's image.
#[test]
fn a_pin_asked_for_alone_is_read_when_it_is_among_every_pin() {
    const PINS: u32 = 24;
    const STEP: u64 = 5 * MS;
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let images: Vec<String> = std::fs::read_dir(format!("{root}/blocks"))
        .unwrap()
        .filter_map(|block| std::fs::read_dir(block.unwrap().path().join("build")).ok())
        .flatten()
        .map(|file| file.unwrap().path().to_str().unwrap().to_owned())
        .filter(|path| path.ends_with(".hex"))
        .collect();
    assert!(images.len() > 20, "{} images", images.len());
    let mut read = 0;
    for path in images {
        let path = path.strip_prefix(&format!("{root}/")).unwrap();
        let reads = |asked: u64| -> Vec<Vec<Option<u64>>> {
            let mut cpu = load(path);
            cpu.ask_reads(asked);
            (1..=20)
                .map(|n| {
                    cpu.run_until(n * STEP);
                    (0..PINS).map(|pin| cpu.pin_read_at(pin)).collect()
                })
                .collect()
        };
        let every = reads(u64::MAX);
        read += every.last().unwrap().iter().flatten().count();
        for pin in 0..PINS {
            let alone = reads(1 << pin);
            for (n, (every, alone)) in every.iter().zip(&alone).enumerate() {
                let pin = pin as usize;
                assert_eq!(alone[pin], every[pin], "{path}: pin {pin} at stop {n}");
            }
        }
    }
    // The buttons, the sensors and the encoder. Every other Block reads no pin that is off.
    assert!(read >= 7, "the images read {read} pins");
}
