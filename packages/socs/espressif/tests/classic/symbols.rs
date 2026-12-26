//! What stock sketches send to LED strips and read back as runs of levels, through the RMT.

use super::run::{Input, MS, on_both_roms, sketch, split, split_from};
use super::{ROMS, chip, flash};
use orbe_espressif::esp32::{TICK_HZ, Tick};

const US: u64 = TICK_HZ / 1_000_000;

/// How long each level lasts in the bursts of `edges`, which gaps of over 50 us part. The last
/// low of a burst has no end.
pub fn bursts(edges: &[(Tick, bool)]) -> Vec<Vec<u64>> {
    let mut bursts = vec![Vec::new()];
    for pair in edges.windows(2) {
        let length = pair[1].0.0 - pair[0].0.0;
        if length > 50 * US && !pair[0].1 {
            bursts.push(Vec::new());
        } else {
            bursts.last_mut().unwrap().push(length);
        }
    }
    bursts.retain(|burst| !burst.is_empty());
    bursts
}

/// How long an LED strip's 0 and 1 are high and low, in tenths of a microsecond.
pub type Bits = [[u64; 2]; 2];
/// The core's timing, which Adafruit NeoPixel shares, and FastLED's.
pub const CORE: Bits = [[4, 8], [8, 4]];
const FASTLED: Bits = [[2, 10], [8, 3]];

/// The bytes one burst sends to an LED strip.
pub fn bytes(burst: &[u64], bits: Bits) -> Vec<u8> {
    let bits = bits.map(|bit| bit.map(|tenths| tenths * US / 10));
    let bit = |pair: &[u64]| match *pair {
        [high] if high == bits[0][0] || high == bits[1][0] => u8::from(high == bits[1][0]),
        [high, low] if [high, low] == bits[1] => 1,
        [high, low] if [high, low] == bits[0] => 0,
        _ => panic!("no bit of an LED strip: {pair:?}"),
    };
    let bits: Vec<u8> = burst.chunks(2).map(bit).collect();
    let byte = |bits: &[u8]| bits.iter().fold(0, |byte, bit| byte << 1 | bit);
    bits.chunks(8).map(byte).collect()
}

#[test]
fn led_strips_get_their_colors_bit_for_bit() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "pixels", &[4, 18], &[], 250);
        let app = seen.app();
        assert_eq!(app.last().unwrap(), "done");
        let one = bursts(&seen.edges(4));
        let one: Vec<_> = one.iter().map(|burst| bytes(burst, CORE)).collect();
        assert_eq!(one, [[0x00, 0x81, 0xff], [0; 3]], "green, red and blue");
        // The strip's 720 bits are over ten times what the channel's memory holds.
        let strip = bursts(&seen.edges(18));
        let strip: Vec<_> = strip.iter().map(|burst| bytes(burst, CORE)).collect();
        let first: Vec<u8> = (0..30).flat_map(|n| [255 - n, n, 0x55]).collect();
        assert_eq!(strip, [first, [2, 1, 3].repeat(30)]);
    });
}

#[test]
fn fastled_sends_its_own_timing() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "fastled", &[18], &[], 200);
        assert_eq!(seen.app(), ["done"]);
        let strip = bursts(&seen.edges(18));
        let strip: Vec<_> = strip.iter().map(|burst| bytes(burst, FASTLED)).collect();
        let first: Vec<u8> = (0..10).flat_map(|n| [255 - n, n, 0x55]).collect();
        assert_eq!(strip, [first, [2, 1, 3].repeat(10)]);
    });
}

/// Two runs on GPIO4 after the sketch asks for each, both with a spike of 2 us at 60 us.
fn runs() -> Vec<Input> {
    let levels = [
        (0, true),
        (60, false),
        (62, true),
        (100, false),
        (350, true),
        (1000, false),
    ];
    let run = |from: u64| levels.map(|(at, level)| (Tick(from * MS + at * US), 4, level));
    [run(150), run(200)].concat()
}

#[test]
fn runs_of_levels_go_out_and_come_back() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "symbols", &[4, 18], &runs(), 400);
        let app = seen.app();
        assert!(app[0].ends_with("4329 "), "{app:?}");
        assert!(app[1].ends_with("holds by itself."), "{app:?}");
        let app = &app[2..];
        // The last low before the receiver goes idle has no length.
        let told = [
            "sent 1",
            "looped",
            "plain 1, 3: 1/60 0/2 1/38 0/250 1/650 0/0",
            "filtered 1, 2: 1/100 0/250 1/650 0/0",
            "own 1, 3: 1/100 0/50 1/20 0/30 1/7 0/0",
            "done",
        ];
        assert_eq!(app[..6], told);
        // The end of the loop comes after IDF has cleared it, so the next write takes it for its
        // own. A board prints the same cause and address.
        assert!(app[6].contains("panic'ed (LoadProhibited)"), "{app:?}");
        assert!(
            app.iter()
                .any(|line| line.starts_with("EXCVADDR: 0x00000018"))
        );

        let bursts = bursts(&seen.edges(18));
        let us = |lengths: &[u64]| lengths.iter().map(|us| us * US).collect::<Vec<_>>();
        // The idle level goes high a store before the send starts.
        let first = bursts[0][0] - 5 * US;
        assert!((1..US / 10).contains(&first), "{first}");
        let ramp: Vec<u64> = (0..200).flat_map(|n| [5 + n / 2, 10]).collect();
        assert_eq!(bursts[0][1..400], us(&ramp)[1..]);
        // A loop idles for one clock between two rounds.
        let looped = &bursts[0][402..];
        let round = us(&[100, 50, 20, 31]);
        assert!(looped.len() > 90, "{}", looped.len());
        assert!(looped.chunks(4).all(|part| round.starts_with(part)));
        assert_eq!(bursts[1], us(&[100, 50, 20, 30, 7]));
    });
}

#[test]
fn a_run_with_the_rmt_is_the_same_however_it_is_split() {
    std::thread::scope(|scope| {
        scope.spawn(|| split("pixels", &[4, 18], &[], 200));
        scope.spawn(|| split("fastled", &[18], &[], 200));
        scope.spawn(|| split("symbols", &[18], &runs(), 250));
        scope.spawn(|| split("symbols", &[], &runs(), 250));
    });
}

/// Runs the sketch `name` with what it sends to `pads` told whole, however it is split, and holds
/// each edge and each byte to those of the run on edges. It gives how many sends were whole.
fn whole(name: &str, pads: &[u8], inputs: &[Input], ms: u64) -> usize {
    let edges = sketch(&ROMS[1], name, pads, inputs, ms);
    let mut start = chip(&ROMS[1], flash(name), pads);
    start.tell_pulses(pads);
    let told = split_from(&start, name, inputs, ms);
    for &pad in pads {
        assert_eq!(told.edges(pad), edges.edges(pad), "{name}, GPIO{pad}");
    }
    assert_eq!((told.app(), told.sent), (edges.app(), edges.sent), "{name}");
    told.trains.len()
}

/// A send told whole has the levels of its edges, tick for tick. One that loops, or that a receiver
/// of the chip hears, goes on as edges.
#[test]
fn a_send_told_whole_has_the_levels_of_its_edges() {
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(whole("pixels", &[4, 18], &[], 200), 4));
        scope.spawn(|| assert_eq!(whole("fastled", &[18], &[], 200), 2));
        scope.spawn(|| assert_eq!(whole("symbols", &[18], &runs(), 400), 3));
    });
}

#[test]
fn a_receiver_ends_idle_or_in_the_middle_of_a_run() {
    // GPIO4 falls for 2 ms at a time, 40 ms apart.
    let low = |n: u64| {
        let from = (160 + 40 * n) * MS;
        [(Tick(from), 4, false), (Tick(from + 2 * MS), 4, true)]
    };
    let inputs = [vec![(Tick(MS), 4, true)], (0..6).flat_map(low).collect()].concat();
    on_both_roms(|rom| {
        let app = sketch(rom, "receivers", &[4], &inputs, 400).app();
        let ends = ["idle: 0 1", "inside a run: 1"];
        let told = [&ends[..], &ends, &["sends: 1 1 1", "read 1, 1: 0/2000 1/0"]].concat();
        assert_eq!(app, told);
    });
    split("receivers", &[4], &inputs, 300);
}
