//! Runs a flash image on an ESP32-S3 alone, or on a classic ESP32 with `esp32` as the last word,
//! to time it or to print what it holds.
//!
//! `two_cores time <flash.bin> <ms>` prints how fast the part after the boot ran.
//! `two_cores trace <flash.bin> <ms> <seed> <longest step in cycles> [from ms]` splits the run at
//! random ticks past `from` and prints a hash of the whole chip at each hundredth split, a running
//! hash of every split's state, and the serial output, so `diff` compares two builds of the engine.
//! `psram` as the last word gives the ESP32-S3 its PSRAM.

use std::hash::{DefaultHasher, Hash, Hasher};

use orbe_espressif::esp32;
use orbe_espressif::s3::{App, Boot, Esp32s3, PsramKind, Tick};

/// Ticks in a millisecond and in a cycle at 240 MHz.
const MS: u64 = 480_000;
const CYCLE: u64 = 2;

enum Chip {
    S3(Box<Esp32s3>),
    Classic(Box<esp32::Esp32>),
}

impl Chip {
    fn run_until(&mut self, limit: Tick) -> Option<String> {
        match self {
            Chip::S3(chip) => chip.run_until(limit).map(|halt| format!("{halt:?}")),
            Chip::Classic(chip) => {
                let halt = chip.run_until(limit)?;
                match halt {
                    esp32::Halt::Record(_) => drop(chip.take_record()),
                    esp32::Halt::Sample(_, pad) => chip.sample(pad, 1.0),
                    esp32::Halt::Fault(..) => {
                        eprintln!("{halt:?}");
                        std::process::exit(1);
                    }
                    _ => {}
                }
                Some(format!("{halt:?}"))
            }
        }
    }
}

fn classic(path: &str) -> esp32::Esp32 {
    let home = std::env::var("HOME").expect("HOME");
    let rom = "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31";
    let rom = std::fs::read(format!("{home}/.cache/orbe/blobs/{rom}")).expect("the ROM");
    let boot = esp32::Boot {
        revision: esp32::Revision::V3,
        rom: &rom,
        flash: std::fs::read(path).expect("the flash image").into(),
        nets: &[4],
    };
    esp32::Esp32::power_on(&boot).expect("a flash it starts from")
}

fn chip(path: &str, psram: bool) -> Esp32s3 {
    let rom = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scene/rom/esp32s3_rev0_rom.elf"
    );
    let rom = std::fs::read(rom).expect("the ROM");
    let flash = std::fs::read(path).expect("the flash image");
    let app = App::parse(&[(0, &flash)]).expect("an app in the image");
    let mut chip = Esp32s3::boot(
        &[4, 5, 10, 11, 12, 43],
        Boot {
            rom: &rom,
            flash: app.flash.clone(),
            entry: app.entry,
            segments: &app.segments,
        },
    );
    if psram {
        chip.use_psram(PsramKind::Octal8Mb);
    }
    chip
}

/// The chip's whole state as text, without the code id, which counts through the process. The
/// last stamp counts from the tick the cores reached, as `Soc::take_bookkeeping` compares it.
fn state(chip: &Chip) -> u64 {
    let chip = match chip {
        Chip::S3(chip) => chip,
        Chip::Classic(chip) => {
            return hashed(&format!("{chip:?}").replace(", ahead: Ahead", ""));
        }
    };
    let mut text = format!("{chip:?}").replace(", ahead: Ahead", "");
    let at = text.rfind("latest: Tick(").expect("the last stamp") + 13;
    let end = at + text[at..].find(')').expect("its end");
    let latest: u64 = text[at..end].parse().expect("a tick");
    text.replace_range(at..end, &latest.max(chip.tick().0).to_string());
    hashed(&text)
}

fn hashed(text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    let mut rest = text;
    while let Some(at) = rest.find(", id: ") {
        rest[..at].hash(&mut hash);
        let tail = &rest[at + 6..];
        rest = &tail[tail.find(',').unwrap_or(0)..];
    }
    rest.hash(&mut hash);
    hash.finish()
}

fn drain(chip: &mut Chip, through: Tick, serial: &mut Vec<u8>) {
    let chip = match chip {
        Chip::S3(chip) => chip,
        Chip::Classic(chip) => {
            serial.extend(chip.take_sent(0).into_iter().map(|(_, byte)| byte));
            return;
        }
    };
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
    let mut chip = if args.iter().any(|arg| arg == "esp32") {
        Chip::Classic(Box::new(classic(&args[1])))
    } else {
        Chip::S3(Box::new(chip(
            &args[1],
            args.iter().any(|arg| arg == "psram"),
        )))
    };
    let mut serial = Vec::new();
    if args[0] == "time" {
        // The first part is the boot. The rest is the sketch, in steps of 1 ms as a session takes.
        let mut at = 0;
        let mut from = None;
        let boot: u64 = if matches!(chip, Chip::S3(_)) { 60 } else { 700 };
        while at < end.0 {
            at += MS;
            while chip.run_until(Tick(at)).is_some() {}
            drain(&mut chip, Tick(at), &mut serial);
            if at == boot * MS {
                #[allow(clippy::disallowed_methods)]
                let now = std::time::Instant::now();
                from = Some(now);
            }
        }
        let took = from.expect("past the boot").elapsed().as_secs_f64();
        let ran = (ms - boot) as f64 / 1000.0;
        println!(
            "{:.3}x  ({ran} s in {took:.2} s)  {:016x}",
            ran / took,
            state(&chip)
        );
        let text = String::from_utf8_lossy(&serial);
        println!(
            "{}",
            text.lines().rev().take(2).collect::<Vec<_>>().join(" | ")
        );
        return;
    }
    let mut x: u64 = (args[3].parse::<u64>().expect("a seed") * 0x9e37_79b9_7f4a_7c15) | 1;
    let longest: u64 = args[4].parse().expect("a step");
    let (mut at, mut count, mut all) = (0, 0u64, DefaultHasher::new());
    // Long steps to `from` milliseconds, then the random ones.
    let from = args
        .get(5)
        .and_then(|arg| arg.parse::<u64>().ok())
        .unwrap_or(0)
        * MS;
    while at < end.0 && count < from / MS + 2500 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        at += if at < from {
            MS
        } else {
            (x % longest + 1) * CYCLE + x / 7 % CYCLE
        };
        while let Some(halt) = chip.run_until(Tick(at)) {
            halt.hash(&mut all);
        }
        drain(&mut chip, Tick(at), &mut serial);
        count += 1;
        if at >= from {
            let state = state(&chip);
            state.hash(&mut all);
            if count % 100 == 0 {
                println!("{at} {state:016x} {:016x}", all.finish());
            }
        }
    }
    println!("{count} splits, all {:016x}", all.finish());
    println!("{}", String::from_utf8_lossy(&serial));
}
