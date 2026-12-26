//! Trial. Measures a netlist whose pieces move.
//!
//! ```text
//! motion run <chunk_us, 0 for one call> <ms,ms,..> < netlist.json
//! motion ticks <count> < netlist.json
//! ```
//!
//! `run` prints JSON: at each time, every piece's place and every column asked for, and a hash of
//! all their bits. `ticks` prints the nanoseconds of one tick of the pieces alone.

use std::io::Read;

use orbe_engine::Session;
use orbe_engine::blob::Blobs;
use orbe_model::Time;
use orbe_motion::{DriveKind, In, Model, Rig};
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .expect("a netlist on stdin");
    if args[1] == "ticks" {
        let count: u32 = args[2].parse().expect("a count");
        let json: Value = serde_json::from_str(&text).expect("JSON");
        let model: Model = serde_json::from_value(json["motion"].clone()).expect("a model");
        println!("{}", ticks(model, count));
        return;
    }
    let chunk: u64 = args[2].parse().expect("microseconds");
    let mut session = Session::open_json(text.as_bytes(), &Blobs::default())
        .unwrap_or_else(|_| panic!("the netlist opens"));
    let mut rows = Vec::new();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for ms in args[3].split(',') {
        let to = ms.parse::<u64>().expect("milliseconds") * 1_000_000_000;
        while chunk > 0 && session.now().as_ps() + chunk * 1_000_000 < to {
            session.advance_to(Time::from_ps(session.now().as_ps() + chunk * 1_000_000));
        }
        session.advance_to(Time::from_ps(to));
        let probe = session.probe().unwrap_or_else(|_| panic!("a probe"));
        let mut row = json!({ "ms": to / 1_000_000_000 });
        for (name, value) in probe.refs().iter().zip(probe.values()) {
            let name = format!("{name}");
            hash = (hash ^ value.get().to_bits()).wrapping_mul(0x100_0000_01b3);
            if name.ends_with(".rpm") || name.ends_with(".i") {
                row[name] = json!(value.get());
            }
        }
        for reading in session.moving().iter().flat_map(|rig| rig.readings()) {
            for v in reading.at.iter().chain(&reading.turn) {
                hash = (hash ^ v.to_bits()).wrapping_mul(0x100_0000_01b3);
            }
            row[&reading.name] = json!({ "at": reading.at, "joint": reading.joint });
        }
        rows.push(row);
    }
    println!(
        "{}",
        json!({ "hash": format!("{hash:016x}"), "rows": rows })
    );
}

/// A drive that stays busy: each servo is asked for one angle, then another, and each motor
/// holds a small current.
fn ticks(model: Model, count: u32) -> f64 {
    let mut rig = Rig::new(model).expect("the engine is in this build");
    let kinds: Vec<DriveKind> = rig.drives().iter().map(|drive| drive.kind).collect();
    #[allow(clippy::disallowed_methods)]
    let start = std::time::Instant::now();
    for tick in 0..count {
        let far = if tick / 1000 % 2 == 0 { 90.0 } else { 150.0 };
        let inputs: Vec<In> = (kinds.iter())
            .map(|kind| match kind {
                DriveKind::Servo { .. } => In::Servo {
                    command_deg: Some(far),
                    volts: 4.8,
                },
                DriveKind::Motor { .. } => In::Motor { amps: 0.05 },
            })
            .collect();
        std::hint::black_box(rig.tick(&inputs));
    }
    start.elapsed().as_nanos() as f64 / f64::from(count)
}
