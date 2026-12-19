//! Prototype: where a live session's wall time goes. Opens each Block given, steps 2 s as twenty
//! `step 100ms`, and prints one JSON line with the engine's profile and the session's own time.
#![allow(clippy::all, clippy::pedantic, clippy::disallowed_methods, clippy::disallowed_types)]
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use orbe_session::{Command, Files, Live};

fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn main() {
    for dir in std::env::args().skip(1) {
        let target = Path::new(&dir).canonicalize().unwrap();
        let mut live = Live::new("p", Files::disk());
        let open = Command::parse("open", &target).unwrap().unwrap();
        let t0 = clock();
        let reply = live.run(&open);
        assert!(reply.ok(), "{dir}: {}", reply.text());
        let opened = clock() - t0;
        let step = Command::parse("step 100ms", &target).unwrap().unwrap();
        orbe_engine::profile::start(clock);
        let t1 = clock();
        for _ in 0..20 {
            let reply = live.run(&step);
            assert!(reply.ok(), "{dir}: {}", reply.text());
        }
        let stepped = clock() - t1;
        let p = orbe_engine::profile::finish().unwrap();
        println!(
            "{}",
            serde_json::json!({
                "block": target.file_name().unwrap().to_string_lossy(),
                "open_ms": opened as f64 / 1e6,
                "steps_ms": stepped as f64 / 1e6,
                "engine": p,
                "session_ms": (stepped as f64 - p.total_ns as f64) / 1e6,
            })
        );
    }
}
