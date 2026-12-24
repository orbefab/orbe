//! What the pulse counter makes of the edges on the classic ESP32's pads.

use super::run::{Input, MS, on_both_roms, sketch, split};
use orbe_espressif::esp32::{TICK_HZ, Tick};

const US: u64 = TICK_HZ / 1_000_000;

/// The levels of a full step of an encoder's two outputs, which rest high.
const STEP: [(bool, bool); 4] = [(false, true), (false, false), (true, false), (true, true)];

/// `steps` of an encoder on `pads` from `from` us on, each level for `each` us, and backward
/// with `back`.
fn turn(pads: [u8; 2], from: u64, steps: u64, each: u64, back: bool) -> Vec<Input> {
    let edges = (0..4 * steps).flat_map(|n| {
        let (a, b) = STEP[n as usize % 4];
        let (a, b) = if back { (b, a) } else { (a, b) };
        let at = Tick((from + n * each) * US);
        [(at, pads[0], a), (at, pads[1], b)]
    });
    edges.collect()
}

/// Both encoders at rest, then the turns the test counts.
fn turns() -> Vec<Input> {
    let rest = [32, 33, 34, 35].map(|pad| (Tick(MS), pad, true));
    let mut inputs = [
        rest.to_vec(),
        turn([32, 33], 152_000, 20, 50, false),
        turn([34, 35], 160_000, 3, 200, false),
        turn([32, 33], 180_000, 5, 30, true),
        turn([34, 35], 182_000, 1, 200, true),
    ]
    .concat();
    // A bounce of 3 us is shorter than the library's filter of 3.1 us, and one of 20 us is not.
    for (at, level) in [(0, false), (3, true), (100, false), (120, true)] {
        inputs.push((Tick((200_000 + at) * US), 34, level));
    }
    inputs
}

#[test]
fn encoders_count_both_ways_and_past_a_bounce() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "encoder", &[32, 33, 34, 35], &turns(), 260);
        let app = seen.app();
        let told = app.iter().skip_while(|line| *line != "ready");
        // Four counts a step on the first encoder and two on the second, which calls back at each.
        let first = [
            "ready",
            "full 1000, half 0, 0 calls",
            "full 920, half -6, 6 calls",
            "full 940, half -4, 8 calls",
            "full 940, half -4, 10 calls",
        ];
        assert!(told.take(5).eq(first), "{app:#?}");
    });
}

#[test]
fn the_counter_agrees_with_the_led_pwm_it_counts() {
    on_both_roms(|rom| {
        let app = sketch(rom, "counter", &[], &[], 200).app();
        let number = |line: &str, before: &str| -> i32 {
            let (_, rest) = line.split_once(before).expect(line);
            let digits = rest.find([',', ' ']).unwrap_or(rest.len());
            rest[..digits].parse().expect(line)
        };
        // 1 ms and what the calls around it take, at 40 MHz.
        let rises = number(&app[0], "40 MHz: ");
        assert!((40_000..40_400).contains(&rises), "{app:?}");
        assert!(app[0].ends_with("4 at 10000, 4 at 2500"), "{app:?}");
        assert_eq!(app[1..3], ["stopped: 0", "shut: 0"]);
        // Two edges a microsecond.
        let up = number(&app[3], "up: ");
        assert!((200..206).contains(&up), "{app:?}");
        let down = number(&app[4], "down: ") - up;
        assert!((-606..=-600).contains(&down), "{app:?}");
        assert!(app[4].ends_with("1 at 0, 1 at -300"), "{app:?}");
        assert_eq!(app[5..], ["filtered: 0", "done"]);
    });
}

#[test]
fn a_run_with_the_counter_is_the_same_however_it_is_split() {
    std::thread::scope(|scope| {
        scope.spawn(|| split("encoder", &[32, 33, 34, 35], &turns(), 230));
        scope.spawn(|| split("counter", &[18], &[], 110));
    });
}

#[test]
fn steps_of_2_past_either_end_of_16_bits_meet_the_limit() {
    on_both_roms(|rom| {
        let app = sketch(rom, "limits", &[], &[], 400).app();
        // The step past the limit starts the count again from 0, with one call for each end.
        let up = "32766, 0, 6: 0 low and 1 high";
        let down = "-32766, 0, -6: 1 low and 1 high";
        assert_eq!(app, [up, down, up, down, "done"]);
    });
}
