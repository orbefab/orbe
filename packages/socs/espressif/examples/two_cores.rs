//! Runs an ESP32-S3 flash image on the chip alone, to time it or to print what it holds.
//!
//! `two_cores time <flash.bin> <ms> [psram]` prints how long the run took.
//! `two_cores trace <flash.bin> <ms> <seed> <longest step in cycles> [psram]` splits the run at
//! random ticks and prints a hash of the whole chip at each hundredth split, a running hash of
//! every split's state, and every halt, so two builds of the engine can be compared by `diff`.

use std::hash::{DefaultHasher, Hash, Hasher};

use orbe_espressif::s3::{App, Boot, Esp32s3, PsramKind, Tick};

/// Ticks in a millisecond and in a cycle at 240 MHz.
const MS: u64 = 480_000;
const CYCLE: u64 = 2;

fn chip(path: &str, psram: bool) -> Esp32s3 {
    let rom = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scene/rom/esp32s3_rev0_rom.elf");
    let rom = std::fs::read(rom).expect("the ROM");
    let flash = std::fs::read(path).expect("the flash image");
    let app = App::parse(&[(0, &flash)]).expect("an app in the image");
    let mut chip = Esp32s3::boot(
        &[4, 5, 10, 11, 12, 43],
        Boot { rom: &rom, flash: app.flash.clone(), entry: app.entry, segments: &app.segments },
    );
    if psram {
        chip.use_psram(PsramKind::Octal8Mb);
    }
    chip
}

/// The chip's whole state as text, without the code id, which counts through the process. The
/// last stamp counts from the tick the cores reached, as `Soc::take_bookkeeping` compares it.
fn state(chip: &Esp32s3) -> u64 {
    let mut text = format!("{chip:?}").replace(", ahead: Ahead", "");
    let at = text.rfind("latest: Tick(").expect("the last stamp") + 13;
    let end = at + text[at..].find(')').expect("its end");
    let latest: u64 = text[at..end].parse().expect("a tick");
    text.replace_range(at..end, &latest.max(chip.tick().0).to_string());
    let mut hash = DefaultHasher::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find(", id: ") {
        rest[..at].hash(&mut hash);
        let tail = &rest[at + 6..];
        rest = &tail[tail.find(',').unwrap_or(0)..];
    }
    rest.hash(&mut hash);
    hash.finish()
}

fn drain(chip: &mut Esp32s3, through: Tick, serial: &mut Vec<u8>) {
    chip.take_transfers().for_each(drop);
    chip.take_duties().for_each(drop);
    chip.take_trains().for_each(drop);
    while let Some((_, byte)) = chip.take_sent(through) {
        serial.push(byte);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ms: u64 = args[2].parse().expect("milliseconds");
    let end = Tick(ms * MS);
    let mut chip = chip(&args[1], args.iter().any(|arg| arg == "psram"));
    let mut serial = Vec::new();
    if args[0] == "time" {
        // The first 60 ms is the boot. The rest is the sketch, in steps of 1 ms as a session takes.
        let mut at = 0;
        let mut from = None;
        while at < end.0 {
            at += MS;
            while chip.run_until(Tick(at)).is_some() {}
            drain(&mut chip, Tick(at), &mut serial);
            if at == 60 * MS {
                #[allow(clippy::disallowed_methods)]
                let now = std::time::Instant::now();
                from = Some(now);
            }
        }
        let took = from.expect("over 60 ms").elapsed().as_secs_f64();
        let ran = (ms - 60) as f64 / 1000.0;
        println!("{:.3}x  ({ran} s in {took:.2} s)  {:016x}", ran / took, state(&chip));
        let text = String::from_utf8_lossy(&serial);
        println!("{}", text.lines().rev().take(2).collect::<Vec<_>>().join(" | "));
        return;
    }
    let mut x: u64 = args[3].parse::<u64>().expect("a seed") * 0x9e37_79b9_7f4a_7c15 | 1;
    let longest: u64 = args[4].parse().expect("a step");
    let (mut at, mut count, mut all) = (0, 0u64, DefaultHasher::new());
    // Long steps to `from` milliseconds, then the random ones.
    let from = args.get(5).and_then(|arg| arg.parse::<u64>().ok()).unwrap_or(0) * MS;
    while at < end.0 && count < from / MS + 2500 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        at += if at < from { MS } else { (x % longest + 1) * CYCLE + x / 7 % CYCLE };
        while let Some(halt) = chip.run_until(Tick(at)) {
            format!("{halt:?}").hash(&mut all);
        }
        drain(&mut chip, Tick(at), &mut serial);
        count += 1;
        if at >= from {
            let state = state(&chip);
            state.hash(&mut all);
            if std::env::var("DUMP").is_ok_and(|n| n == count.to_string()) {
                let text = format!("{chip:#?}").replace("ahead: Ahead,", "");
                std::fs::write(std::env::var("OUT").unwrap(), text).unwrap();
                return;
            }
            if std::env::var("EACH").is_ok() {
                println!("{count} {at} {state:016x}");
            }
            if count % 100 == 0 {
                println!("{at} {state:016x} {:016x}", all.finish());
            }
        }
    }
    println!("{count} splits, all {:016x}", all.finish());
    println!("{}", String::from_utf8_lossy(&serial));
}
