//! A passive buzzer reads the frequency of the drive across its coil, and 0 when that
//! drive has stopped. The pins are `+` and `-`. A peak outside 3 V to 5 V warns and still sounds.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live, Show};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), out);
            } else {
                out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    walk(&repo().join("parts"), "", &mut files);
    files
}

/// The committed image of the sketch `name`.
fn image(name: &str) -> Vec<u8> {
    std::fs::read(repo().join(format!("packages/engine/tests/firmware/sketch/{name}.hex"))).unwrap()
}

fn opened(hex: &str, parts: &str, wires: &str) -> Live {
    opened_image(hex, image(hex), parts, wires)
}

fn opened_image(hex: &str, image: Vec<u8>, parts: &str, wires: &str) -> Live {
    let block = std::fs::read(repo().join("blocks/nano-buzzer/block.jsonc")).unwrap();
    let scene = format!(
        r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "firmware/{hex}.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    {parts}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [{wires}]
}}
"#
    );
    let files = Files::memory([
        ("block.jsonc".to_string(), block),
        (format!("firmware/{hex}.hex"), image),
        ("scene.jsonc".to_string(), scene.into_bytes()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    let open = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(open.ok(), "{}", open.text());
    live
}

fn tone_scene(wires: &str) -> Live {
    opened(
        "tone",
        r#""r1": { "type": "resistor-axial", "resistance": "220" },
    "bz": { "type": "buzzer-12mm" }"#,
        wires,
    )
}

fn drive_scene(wires: &str) -> Live {
    opened("drive", r#""bz": { "type": "buzzer-12mm" }"#, wires)
}

const DIVIDER: &str = r#"["nano.D8", "r1.a"], ["r1.b", "bz.+"], ["bz.-", "nano.GND"]"#;
const DRIVE: &str = r#"["nano.D8", "bz.+"], ["bz.-", "nano.GND"]"#;

/// A time a reply gives in ms, in picoseconds.
fn ps(ms: &serde_json::Value) -> u64 {
    (ms.as_f64().unwrap() * 1e9).round() as u64
}

fn run(live: &mut Live, line: &str) -> orbe_session::Reply {
    live.run(&Command::parse(line, Path::new(".")).unwrap().unwrap())
}

fn hz(live: &mut Live) -> f64 {
    let reply = run(live, "get @bz.hz");
    assert!(reply.ok(), "{}", reply.text());
    reply.json()["data"]["value"]
        .as_f64()
        .unwrap_or_else(|| panic!("{}", reply.text()))
}

fn volts(live: &mut Live) -> f64 {
    let reply = run(live, "get @bz.v");
    assert!(reply.ok(), "{}", reply.text());
    reply.json()["data"]["value"].as_f64().unwrap().abs()
}

fn diagnostics(live: &mut Live) -> Vec<(String, String)> {
    let json = run(live, "snapshot").json();
    json["data"]["diagnostics"]
        .as_array()
        .unwrap_or_else(|| panic!("{json}"))
        .iter()
        .map(|d| {
            (
                d["code"].as_str().unwrap().to_string(),
                d["message"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn phase(live: &mut Live, name: &str) {
    let reply = run(
        live,
        &format!(r#"step --until serial contains "{name}" --timeout 5s"#),
    );
    assert!(reply.ok(), "{name}: {}", reply.text());
}

fn near(got: f64, want: f64, tol: f64) -> bool {
    (got - want).abs() <= want.abs() * tol
}

fn assert_near(got: f64, want: f64, tol: f64) {
    assert!(near(got, want, tol), "{got} is not within {tol} of {want}");
}

/// Samples `n` times, stepping `step` before each read. The first read is after one step.
fn sweep(live: &mut Live, step: &str, n: usize) -> Vec<f64> {
    (0..n)
        .map(|_| {
            assert!(run(live, step).ok());
            hz(live)
        })
        .collect()
}

#[test]
fn a_series_resistor_plays_440_and_warns_that_the_coil_is_under_3_v() {
    let mut live = tone_scene(DIVIDER);
    assert!(run(&mut live, "step 100ms").ok());
    assert_near(hz(&mut live), 440.0, 0.001);
    let found = diagnostics(&mut live);
    assert!(
        !found.iter().any(|(code, _)| code == "rating.current"),
        "the 220 ohm keeps the pin inside its current rating: {found:?}"
    );
    let voltage: Vec<_> = found
        .iter()
        .filter(|(code, _)| code == "rating.voltage")
        .collect();
    assert_eq!(voltage.len(), 1, "drive under 3 V: {found:?}");
    assert!(
        voltage[0].1.contains("operating voltage"),
        "{}",
        voltage[0].1
    );
    let mut peak = 0.0_f64;
    for _ in 0..8 {
        assert!(run(&mut live, "step 1ms").ok());
        peak = peak.max(volts(&mut live));
    }
    assert!(peak < 3.0, "220 ohm coil peak {peak} V");
    assert!(run(&mut live, "step 600ms").ok());
    let quiet = hz(&mut live);
    assert!(quiet < 1.0, "rest read {quiet}");
    // 708 ms in, `tone(8, 440, 500)` once a second has sounded for 500 ms.
    let over = drive_over_ps(&mut live);
    assert!(
        (490_000_000_000..=510_000_000_000).contains(&over),
        "500 ms of tone counted {over} ps"
    );
}

#[test]
fn a_pin_wired_straight_across_the_coil_still_plays_and_warns() {
    let mut live = opened(
        "tone",
        r#""bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.D8", "bz.+"], ["bz.-", "nano.GND"]"#,
    );
    assert!(run(&mut live, "step 100ms").ok());
    assert_near(hz(&mut live), 440.0, 0.001);
    let found = diagnostics(&mut live);
    assert!(
        found.iter().any(|(code, _)| code == "rating.current"),
        "expected rating.current, got {found:?}"
    );
}

#[test]
fn an_npn_from_5_v_plays_inside_3_v_to_5_v_with_no_rating_tripped() {
    let mut live = opened(
        "tone",
        r#""rs": { "type": "resistor-axial", "resistance": "10" },
          "rb": { "type": "resistor-axial", "resistance": "1k" },
          "q1": { "type": "npn-2n2222-to92" },
          "bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.5V", "rs.a"], ["rs.b", "bz.+"], ["bz.-", "q1.collector"],
           ["q1.emitter", "nano.GND"], ["nano.D8", "rb.a"], ["rb.b", "q1.base"]"#,
    );
    assert!(run(&mut live, "step 100ms").ok());
    assert_near(hz(&mut live), 440.0, 0.001);
    let found = diagnostics(&mut live);
    assert!(
        found.iter().all(|(code, _)| !code.starts_with("rating")),
        "ratings tripped: {found:?}"
    );
    let mut peak = 0.0_f64;
    for _ in 0..12 {
        assert!(run(&mut live, "step 1ms").ok());
        peak = peak.max(volts(&mut live));
    }
    assert!(
        (3.0..5.0).contains(&peak),
        "NPN drive peak {peak} V, want 3 V to 5 V"
    );
}

#[test]
fn whole_kilohertz_tones_read_steadily() {
    let mut live = drive_scene(DRIVE);
    for (name, want) in [("khz", 1000.0), ("two", 2000.0), ("four", 4000.0)] {
        phase(&mut live, name);
        assert!(run(&mut live, "step 40ms").ok());
        let got = sweep(&mut live, "step 10ms", 4);
        for hz in &got {
            assert_near(*hz, want, 0.001);
        }
    }
}

#[test]
fn a_31_hz_tone_reads_steadily_and_a_25_hz_click_train_reads_0() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "low");
    assert!(run(&mut live, "step 70ms").ok());
    let low = sweep(&mut live, "step 20ms", 5);
    for hz in &low {
        assert_near(*hz, 31.0, 0.01);
    }
    // 40 ms between clicks is a rest, longer than any half-cycle of a note.
    phase(&mut live, "clicks");
    assert!(run(&mut live, "step 100ms").ok());
    let clicks = sweep(&mut live, "step 10ms", 8);
    assert!(clicks.iter().all(|hz| *hz == 0.0), "{clicks:?}");
}

#[test]
fn notes_at_440_880_and_2048_are_within_a_tenth_of_a_percent() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "notes");
    assert!(run(&mut live, "step 35ms").ok());
    assert_near(hz(&mut live), 440.0, 0.001);
    assert!(run(&mut live, "step 40ms").ok());
    assert_near(hz(&mut live), 880.0, 0.001);
    assert!(run(&mut live, "step 40ms").ok());
    assert_near(hz(&mut live), 2048.0, 0.001);
}

#[test]
fn a_rising_note_reads_its_pitch_within_one_period_and_not_a_blend() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "up");
    assert!(run(&mut live, "step 70ms").ok());
    let got = sweep(&mut live, "step 1ms", 50);
    assert_eq!(only_notes(&got, &[440.1, 880.3]), [440.1, 880.3], "{got:?}");
    let last_440 = got.iter().rposition(|hz| near(*hz, 440.1, 0.005)).unwrap();
    let first_880 = got.iter().position(|hz| near(*hz, 880.3, 0.005)).unwrap();
    assert!(first_880 - last_440 <= 3, "880 lagged: {got:?}");
}

#[test]
fn a_falling_note_does_not_read_silence() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "down");
    assert!(run(&mut live, "step 80ms").ok());
    let got = sweep(&mut live, "step 1ms", 50);
    assert!(
        got.iter().all(|hz| *hz > 1.0),
        "silence in a melody: {got:?}"
    );
    assert_eq!(only_notes(&got, &[880.3, 440.1]), [880.3, 440.1], "{got:?}");
    let reply = run(&mut live, "step --until @bz.hz '<' 1Hz --timeout 80ms");
    assert!(!reply.ok(), "until stopped on a note: {}", reply.text());
}

#[test]
fn a_melody_of_30_ms_notes_shows_each_note() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "melody");
    settle(&mut live);
    let got = sweep(&mut live, "step 1ms", 110);
    let order = only_notes(&got, &[440.1, 880.3, 661.4]);
    assert_eq!(order, [440.1, 880.3, 661.4, 0.0], "{got:?}");
}

#[test]
fn the_startup_pulse_of_tone_does_not_count_as_a_cycle() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "start");
    for delay in ["step 25ms", "step 15ms", "step 20ms"] {
        assert!(run(&mut live, delay).ok());
        assert_near(hz(&mut live), 600.0, 0.01);
    }
}

#[test]
fn narrow_pwm_reads_steadily() {
    let mut on_nine = drive_scene(r#"["nano.D9", "bz.+"], ["bz.-", "nano.GND"]"#);
    phase(&mut on_nine, "pwm");
    assert!(run(&mut on_nine, "step 30ms").ok());
    assert_near(hz(&mut on_nine), 490.2, 0.05);
    assert!(run(&mut on_nine, "step 25ms").ok());
    let narrow = sweep(&mut on_nine, "step 5ms", 6);
    for hz in &narrow {
        assert_near(*hz, 490.2, 0.05);
    }
    assert!(run(&mut on_nine, "step 20ms").ok());
    let wide = sweep(&mut on_nine, "step 5ms", 6);
    for hz in &wide {
        assert_near(*hz, 490.2, 0.05);
    }

    let mut on_five = drive_scene(r#"["nano.D5", "bz.+"], ["bz.-", "nano.GND"]"#);
    phase(&mut on_five, "pwm");
    assert!(run(&mut on_five, "step 170ms").ok());
    assert_near(hz(&mut on_five), 976.6, 0.01);
}

#[test]
fn a_short_tone_and_no_tone_read_0_at_once() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "brief");
    assert!(run(&mut live, "step 40ms").ok());
    assert_near(hz(&mut live), 440.0, 0.01);
    assert!(run(&mut live, "step 50ms").ok());
    let quiet = hz(&mut live);
    assert!(quiet < 1.0, "50 ms tone still read {quiet}");

    phase(&mut live, "off");
    assert!(run(&mut live, "step 40ms").ok());
    assert_near(hz(&mut live), 880.0, 0.01);
    assert!(run(&mut live, "step 40ms").ok());
    let stopped = hz(&mut live);
    assert!(stopped < 1.0, "noTone still read {stopped}");
}

#[test]
fn dc_unpowered_floating_and_a_buzzer_to_5_v_read_as_a_listener_would() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "dc");
    assert!(run(&mut live, "step 40ms").ok());
    let held = hz(&mut live);
    assert!(held < 1.0, "DC read {held}");

    let mut high_side = opened(
        "tone",
        r#""bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.5V", "bz.+"], ["bz.-", "nano.D8"]"#,
    );
    assert!(run(&mut high_side, "step 100ms").ok());
    assert_near(hz(&mut high_side), 440.0, 0.001);

    let mut open = opened("tone", r#""bz": { "type": "buzzer-12mm" }"#, "");
    assert!(run(&mut open, "step 50ms").ok());
    assert!(hz(&mut open) < 1.0, "unpowered");

    let mut floating = opened(
        "tone",
        r#""bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.D8", "bz.+"]"#,
    );
    assert!(run(&mut floating, "step 50ms").ok());
    assert!(hz(&mut floating) < 1.0, "floating");
}

#[test]
fn ten_kilohertz_reads_and_a_tone_above_hearing_or_analog_write_on_d8_reads_0() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "high");
    assert!(run(&mut live, "step 40ms").ok());
    assert_near(hz(&mut live), 10_000.0, 0.001);
    phase(&mut live, "ultra");
    settle(&mut live);
    let playing = run(&mut live, "step 5ms").json();
    let edges: u64 = playing["data"]["edge_counts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| pin["count"].as_u64().unwrap())
        .sum();
    assert!(edges > 200, "D8 is not playing above 20 kHz: {playing}");
    let ultra = sweep(&mut live, "step 5ms", 8);
    assert!(ultra.iter().all(|hz| *hz == 0.0), "{ultra:?}");
    // D8 has no PWM, so `analogWrite(8, 128)` holds it high.
    phase(&mut live, "flat");
    settle(&mut live);
    let flat = sweep(&mut live, "step 5ms", 6);
    assert!(flat.iter().all(|hz| *hz == 0.0), "{flat:?}");
}

#[test]
fn expect_on_hz_rejects_a_voltage() {
    let mut live = tone_scene(DIVIDER);
    let reply = run(&mut live, "expect @bz.hz > 4V");
    assert!(!reply.ok(), "{}", reply.text());
    assert!(reply.text().contains("Hz"), "{}", reply.text());
}

#[test]
fn the_old_pin_numbers_are_not_pins() {
    let image =
        std::fs::read(repo().join("packages/engine/tests/firmware/sketch/tone.hex")).unwrap();
    let block = std::fs::read(repo().join("blocks/nano-buzzer/block.jsonc")).unwrap();
    let scene = br#"{
      "format": 4,
      "parts": {
        "nano": { "type": "nano-board", "firmware": "firmware/tone.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "bz": { "type": "buzzer-12mm" }
      },
      "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
      "wires": [["nano.D8", "bz.1"], ["bz.2", "nano.GND"]]
    }"#;
    let files = Files::memory([
        ("block.jsonc".to_string(), block),
        ("firmware/tone.hex".to_string(), image),
        ("scene.jsonc".to_string(), scene.to_vec()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    let open = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(!open.ok(), "bz.1 still opened: {}", open.text());
}

/// Steps past the rest that ends the phase before, to 2 ms before the phase's first note.
fn settle(live: &mut Live) {
    assert!(run(live, "step 18ms").ok());
}

/// Each 1 ms reading is 0 or within 0.5% of one of `notes`. The first cycle after `tone()`
/// starts is up to 0.5% short, 9 cents, as the timer was part way through a count. Returns
/// what read in order, each stretch once, with 0 for a rest and no 0 before the first note.
fn only_notes(got: &[f64], notes: &[f64]) -> Vec<f64> {
    let mut order: Vec<f64> = Vec::new();
    for (ms, hz) in got.iter().copied().enumerate() {
        let note = if hz == 0.0 {
            0.0
        } else {
            notes
                .iter()
                .copied()
                .find(|note| near(hz, *note, 0.005))
                .unwrap_or_else(|| panic!("{hz} Hz at {} ms is no note played: {got:?}", ms + 1))
        };
        if order.last() != Some(&note) && !(order.is_empty() && note == 0.0) {
            order.push(note);
        }
    }
    order
}

#[test]
fn a_rest_clears_the_note_before_it() {
    // 1760 Hz, 40 ms quiet, `tone(8, 440, 50)`, 40 ms quiet, `tone(8, 1000)`.
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "rest");
    settle(&mut live);
    let got = sweep(&mut live, "step 1ms", 225);
    let order = only_notes(&got, &[1760.6, 440.1, 1000.0]);
    assert_eq!(order, [1760.6, 0.0, 440.1, 0.0, 1000.0], "{got:?}");
}

#[test]
fn a_fall_of_more_than_an_octave_holds_the_note_until_the_next_one_reads() {
    // 1760 to 220, 880 to 110, 1000 to 31, with no rest between.
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "fall");
    assert!(run(&mut live, "step 25ms").ok());
    let got = sweep(&mut live, "step 1ms", 360);
    let order = only_notes(&got, &[1760.6, 220.1, 880.3, 110.0, 1000.0, 31.0]);
    assert_eq!(
        order,
        [1760.6, 220.1, 880.3, 110.0, 1000.0, 31.0],
        "{got:?}"
    );
    assert!(got.iter().all(|hz| *hz > 0.0), "a note read 0: {got:?}");
}

#[test]
fn a_new_note_reads_its_own_pitch_and_no_blend() {
    // 30 ms notes at 440, 494 and 523, then 31 to 1000 and 110 to 220 with no rest.
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "scale");
    settle(&mut live);
    let got = sweep(&mut live, "step 1ms", 100);
    let order = only_notes(&got, &[440.1, 494.1, 523.0]);
    assert_eq!(order, [440.1, 494.1, 523.0], "{got:?}");
    let right = got.iter().filter(|hz| near(**hz, 494.1, 0.002)).count();
    assert!(right >= 24, "494 read for {right} of 30 ms: {got:?}");

    phase(&mut live, "climb");
    settle(&mut live);
    let got = sweep(&mut live, "step 1ms", 225);
    let order = only_notes(&got, &[31.0, 1000.0, 110.0, 220.1]);
    assert_eq!(order, [31.0, 1000.0, 110.0, 220.1], "{got:?}");
}

#[test]
fn the_first_note_from_silence_reads_its_own_pitch() {
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "low");
    settle(&mut live);
    let got = sweep(&mut live, "step 1ms", 150);
    assert_eq!(only_notes(&got, &[31.0]), [31.0], "{got:?}");

    let mut live = opened(
        "tone",
        r#""rs": { "type": "resistor-axial", "resistance": "10" },
          "rb": { "type": "resistor-axial", "resistance": "1k" },
          "q1": { "type": "npn-2n2222-to92" },
          "bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.5V", "rs.a"], ["rs.b", "bz.+"], ["bz.-", "q1.collector"],
           ["q1.emitter", "nano.GND"], ["nano.D8", "rb.a"], ["rb.b", "q1.base"]"#,
    );
    let got = sweep(&mut live, "step 1ms", 126);
    assert_eq!(only_notes(&got, &[440.1]), [440.1], "{got:?}");
}

/// D8 switches the coil's `-` to ground through a 2N2222. `supply` feeds `+`.
fn switched(parts: &str, supply: &str) -> Live {
    opened(
        "drive",
        &format!(
            r#""rb": {{ "type": "resistor-axial", "resistance": "1k" }},
          "q1": {{ "type": "npn-2n2222-to92" }},
          "bz": {{ "type": "buzzer-12mm" }}, {parts}"#
        ),
        &format!(
            r#"{supply}, ["bz.-", "q1.collector"],
           ["q1.emitter", "nano.GND"], ["nano.D8", "rb.a"], ["rb.b", "q1.base"]"#
        ),
    )
}

#[test]
fn a_coil_whose_supply_is_cut_reads_0_while_the_pin_still_plays() {
    // D9 feeds the coil through 10 ohm. It goes low 100 ms into a 440 Hz tone that plays on
    // for 60 ms.
    let mut live = switched(
        r#""rs": { "type": "resistor-axial", "resistance": "10" }"#,
        r#"["nano.D9", "rs.a"], ["rs.b", "bz.+"]"#,
    );
    phase(&mut live, "cut");
    assert!(run(&mut live, "step 100ms").ok());
    assert_near(hz(&mut live), 440.1, 0.002);
    assert!(run(&mut live, "step 25ms").ok());
    for _ in 0..4 {
        assert!(volts(&mut live) < 0.01);
        assert_eq!(hz(&mut live), 0.0);
        assert!(run(&mut live, "step 10ms").ok());
    }
}

#[test]
fn a_31_hz_coil_whose_supply_is_cut_reads_0_within_17_ms_while_the_base_still_toggles() {
    // `tone(8, 31)` switches the coil through the 2N2222 while D9 feeds it through 10 ohm. D9
    // goes low about 132.5 ms after `drop` prints, and D8 plays on for 60 ms after that.
    let mut live = opened(
        "drop",
        r#""rs": { "type": "resistor-axial", "resistance": "10" },
          "rb": { "type": "resistor-axial", "resistance": "1k" },
          "q1": { "type": "npn-2n2222-to92" },
          "bz": { "type": "buzzer-12mm" }"#,
        r#"["nano.D9", "rs.a"], ["rs.b", "bz.+"], ["bz.-", "q1.collector"],
           ["q1.emitter", "nano.GND"], ["nano.D8", "rb.a"], ["rb.b", "q1.base"]"#,
    );
    phase(&mut live, "drop");
    let (mut got, mut v) = (Vec::new(), Vec::new());
    for _ in 0..185 {
        assert!(run(&mut live, "step 1ms").ok());
        got.push(hz(&mut live));
        v.push(volts(&mut live));
    }
    // Sample `k` is `k + 1` ms in.
    assert_near(got[127], 31.0, 0.005);
    assert!(v[114..132].iter().any(|v| *v > 1.0), "{v:?}");
    assert!(v[133..].iter().all(|v| *v < 0.01), "{v:?}");
    // D9 fell before 134 ms and the coil has not swung since, so 17 ms later it reads 0.
    assert!(got[149..].iter().all(|hz| *hz == 0.0), "{got:?}");
}

#[test]
fn thirty_ms_of_110_hz_just_after_880_hz_reads_110() {
    // `tone(8, 880)` for 40 ms, then `tone(8, 110)` for 30 ms, then `noTone`.
    let mut live = drive_scene(DRIVE);
    phase(&mut live, "after");
    settle(&mut live);
    // `noTone` lands 72 ms in, reads 0 from 89 ms, and `cut` plays at 92 ms.
    let got = sweep(&mut live, "step 1ms", 90);
    let order = only_notes(&got, &[880.3, 110.0]);
    assert_eq!(order, [880.3, 110.0, 0.0], "{got:?}");
}

#[test]
fn a_fresh_tone_through_the_transistor_reads_only_its_note_at_every_1_ms() {
    // `tone(8, 440, 100)` from silence, the first note after the board starts.
    let mut live = switched(
        r#""rs": { "type": "resistor-axial", "resistance": "10" }"#,
        r#"["nano.5V", "rs.a"], ["rs.b", "bz.+"]"#,
    );
    phase(&mut live, "fresh");
    settle(&mut live);
    // The tone ends 102 ms in, reads 0 from 119 ms, and `after` plays again at 122 ms.
    let got = sweep(&mut live, "step 1ms", 121);
    assert_eq!(only_notes(&got, &[440.1]), [440.1, 0.0], "{got:?}");
    let note = got.iter().filter(|hz| near(**hz, 440.1, 0.005)).count();
    assert!(note >= 95, "440 read for {note} ms of 100: {got:?}");
}

fn drive_over_ps(live: &mut Live) -> u64 {
    let json = run(live, "snapshot").json();
    let found: Vec<u64> = json["data"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "rating.voltage")
        .map(|d| ps(&d["data"]["over_ms"]))
        .collect();
    assert_eq!(found.len(), 1, "{json}");
    found[0]
}

#[test]
fn a_drive_over_5_v_counts_while_it_sounds_and_not_while_it_rests() {
    // A 6 V jack feeds the coil. `noTone` lands 160 ms into the `cut` phase's tone.
    let mut live = switched(
        r#""j1": { "type": "barrel-jack-dc21", "voltage": 6 }"#,
        r#"["j1.center", "bz.+"], ["j1.sleeve", "nano.GND"]"#,
    );
    phase(&mut live, "cut");
    assert!(run(&mut live, "step 50ms").ok());
    let sounding = drive_over_ps(&mut live);
    assert!(run(&mut live, "step 100ms").ok());
    let grew = drive_over_ps(&mut live) - sounding;
    assert!(
        (95_000_000_000..=105_000_000_000).contains(&grew),
        "100 ms of tone counted {grew} ps"
    );
    assert!(run(&mut live, "step 60ms").ok());
    let after = drive_over_ps(&mut live);
    assert!(run(&mut live, "step 40ms").ok());
    assert_eq!(drive_over_ps(&mut live), after, "the rest counted");
}

/// The sketch `melody`'s xorshift32.
struct Draw(u32);

impl Draw {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// What one event of a sketch plays: a timer frequency on a pin, or nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    Tone { pin: u8, hz: f64 },
    Pwm { pin: u8, duty: u8, hz: f64 },
    Rest,
}

impl Event {
    fn pin(&self) -> Option<u8> {
        match self {
            Event::Tone { pin, .. } | Event::Pwm { pin, .. } => Some(*pin),
            Event::Rest => None,
        }
    }

    fn hz(&self) -> f64 {
        match self {
            Event::Tone { hz, .. } | Event::Pwm { hz, .. } => *hz,
            Event::Rest => 0.0,
        }
    }
}

/// The frequency Timer2 plays for `tone(pin, f)`, as the AVR runtime 1.8.6 picks its prescaler
/// and compare value.
fn timer2(f: u32) -> f64 {
    let half = 16_000_000 / f / 2;
    let presc = [1, 8, 32, 64, 128, 256, 1024]
        .into_iter()
        .find(|p| half / p - 1 <= 255)
        .unwrap_or(1024);
    let ocr = half / presc - 1;
    16e6 / (2.0 * presc as f64 * (ocr + 1) as f64)
}

/// The rate of `analogWrite` on `pin`. Timer0 runs fast PWM on D5 and D6, Timers 1 and 2
/// phase-correct PWM on D9, D10, D3 and D11.
fn pwm_hz(pin: u8) -> f64 {
    if matches!(pin, 5 | 6) {
        16e6 / 64.0 / 256.0
    } else {
        16e6 / 64.0 / 510.0
    }
}

/// The seed the committed `melody` image draws from.
const MELODY_SEED: u32 = 0x2545_F491;

/// `melody`'s first `n` events from `seed`, in the order it plays them.
fn melody(seed: u32, n: usize) -> Vec<Event> {
    let mut draw = Draw(seed);
    let mut last: u32 = 440;
    let mut out = Vec::new();
    while out.len() < n {
        let kind = draw.below(16);
        let pitch = |draw: &mut Draw| -> u32 {
            match draw.below(16) {
                0 => 31,
                1 => 4000,
                _ => {
                    let octave = draw.below(7);
                    let step = draw.below(1024);
                    (31 << octave) * (1024 + step) / 1024
                }
            }
        };
        let length = |draw: &mut Draw| {
            if draw.below(4) != 0 {
                draw.below(36);
            } else {
                draw.below(296);
            }
        };
        let tone = |f: u32| Event::Tone {
            pin: 8,
            hz: timer2(f),
        };
        let event = if kind < 6 {
            last = pitch(&mut draw);
            length(&mut draw);
            tone(last)
        } else if kind < 8 {
            last = pitch(&mut draw);
            length(&mut draw);
            length(&mut draw);
            tone(last)
        } else if kind == 8 {
            length(&mut draw);
            tone(last)
        } else if kind == 9 {
            let ratio = 2048 + draw.below(6144);
            let f = if draw.below(2) == 1 {
                last * ratio / 1024
            } else {
                last * 1024 / ratio
            };
            last = f.clamp(31, 4000);
            length(&mut draw);
            tone(last)
        } else if kind < 12 {
            if draw.below(4) != 0 {
                draw.below(41);
            } else {
                draw.below(401);
            }
            Event::Rest
        } else {
            let pin = [3, 5, 9][draw.below(3) as usize];
            let duty = [1, 4, 128, 254][draw.below(4) as usize];
            length(&mut draw);
            Event::Pwm {
                pin,
                duty,
                hz: pwm_hz(pin),
            }
        };
        out.push(event);
    }
    out
}

/// The `melody` image with the seed it draws from set to `seed`.
fn melody_image(seed: u32) -> Vec<u8> {
    let text = String::from_utf8(image("melody")).unwrap();
    let mut records: Vec<Vec<u8>> = text
        .lines()
        .map(|line| {
            let hex = line.trim().strip_prefix(':').unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect()
        })
        .collect();
    // Each data byte as its record and its place in that record.
    let places: Vec<(usize, usize)> = records
        .iter()
        .enumerate()
        .filter(|(_, record)| record[3] == 0)
        .flat_map(|(k, record)| (4..4 + record[0] as usize).map(move |i| (k, i)))
        .collect();
    let bytes: Vec<u8> = places.iter().map(|&(k, i)| records[k][i]).collect();
    let at: Vec<usize> = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == MELODY_SEED.to_le_bytes())
        .map(|(at, _)| at)
        .collect();
    assert_eq!(at.len(), 1, "the seed is not in the image once");
    for (byte, &(k, i)) in seed.to_le_bytes().iter().zip(&places[at[0]..]) {
        records[k][i] = *byte;
        let n = records[k].len();
        let sum = records[k][..n - 1]
            .iter()
            .fold(0u8, |sum, b| sum.wrapping_add(*b));
        records[k][n - 1] = sum.wrapping_neg();
    }
    records
        .iter()
        .map(|record| {
            let hex: String = record.iter().map(|b| format!("{b:02X}")).collect();
            format!(":{hex}\n")
        })
        .collect::<String>()
        .into_bytes()
}

/// The events of a sketch that plays a table of steps, `tone_cases` or `tone_stress`, from the
/// table in its source.
fn table(sketch: &str) -> Vec<Event> {
    let source = std::fs::read_to_string(repo().join(format!(
        "packages/engine/tests/firmware/sketch/{sketch}/{sketch}.ino"
    )))
    .unwrap();
    source
        .lines()
        .filter_map(|line| {
            let args = line.trim().strip_prefix("S(")?.strip_suffix("),")?;
            let args: Vec<&str> = args.split(", ").collect();
            let pin: u8 = args[1].parse().unwrap();
            let a: u32 = args[2].parse().unwrap();
            match args[0] {
                "TONE" | "TONE_FOR" | "TONE_AT" => Some(Event::Tone { pin, hz: timer2(a) }),
                "PWM" | "PWM_AT" => Some(Event::Pwm {
                    pin,
                    duty: a as u8,
                    hz: pwm_hz(pin),
                }),
                "NO_TONE" | "PWM_OFF" | "HIGH_DC" => Some(Event::Rest),
                "LOAD" => None,
                op => panic!("{sketch} has no step {op}"),
            }
        })
        .collect()
}

/// A pin edge, `true` for a rise.
type Edge = (u64, bool);

/// What a sketch played: when each event began, each pin's edges, each reading with its time,
/// and when the play ended.
struct Played {
    starts: Vec<u64>,
    edges: BTreeMap<u8, Vec<Edge>>,
    reads: Vec<(u64, f64)>,
    end: u64,
}

/// Plays `image` on the 2N2222 switch, with D3, D5, D8 and D9 each on its base through 1k.
/// The sketch toggles D12 as each event starts. Steps `step_ps` at a time, and reads `@bz.hz`
/// after each step when `read`, until `n` events have started and the last has had 300 ms.
/// Without `read` the board plays alone, as the pins' edges do not depend on the circuit.
fn play(image: Vec<u8>, n: usize, step_ps: u64, read: bool) -> Played {
    let mut live = if !read {
        opened_image("sketch", image, r#""bz": { "type": "buzzer-12mm" }"#, "")
    } else {
        opened_image(
            "sketch",
            image,
            r#""rb": { "type": "resistor-axial", "resistance": "1k" },
          "r3": { "type": "resistor-axial", "resistance": "1k" },
          "r5": { "type": "resistor-axial", "resistance": "1k" },
          "r9": { "type": "resistor-axial", "resistance": "1k" },
          "rs": { "type": "resistor-axial", "resistance": "10" },
          "q1": { "type": "npn-2n2222-to92" },
          "bz": { "type": "buzzer-12mm" }"#,
            r#"["nano.5V", "rs.a"], ["rs.b", "bz.+"], ["bz.-", "q1.collector"],
           ["q1.emitter", "nano.GND"], ["nano.D8", "rb.a"], ["rb.b", "q1.base"],
           ["nano.D3", "r3.a"], ["r3.b", "q1.base"], ["nano.D5", "r5.a"], ["r5.b", "q1.base"],
           ["nano.D9", "r9.a"], ["r9.b", "q1.base"]"#,
        )
    };
    let step = format!("step {}ns", step_ps / 1000);
    let mut starts = Vec::new();
    let mut edges: BTreeMap<u8, Vec<Edge>> = BTreeMap::new();
    let mut reads = Vec::new();
    let mut end = u64::MAX;
    loop {
        let json = run(&mut live, &step).json_with(&Show {
            edges: Some(Vec::new()),
            art: false,
        });
        let data = &json["data"];
        assert_eq!(data["edges_more"], 0, "a step left out edges: {data}");
        for change in data["edges"].as_array().unwrap() {
            let at = ps(&change["at_ms"]);
            let high = change["level"] == "high";
            let pin = change["refs"][0].as_str().unwrap();
            match pin
                .strip_prefix("nano.D")
                .and_then(|d| d.parse::<u8>().ok())
            {
                Some(12) => starts.push(at),
                Some(d @ (3 | 5 | 8 | 9)) => edges.entry(d).or_default().push((at, high)),
                _ => {}
            }
        }
        let now = ps(&data["from_ms"]) + step_ps;
        if read {
            reads.push((now, hz(&mut live)));
        }
        if starts.len() >= n && end == u64::MAX {
            end = now + 300_000_000_000;
        }
        if now >= end {
            break;
        }
    }
    Played {
        starts,
        edges,
        reads,
        end,
    }
}

/// How far an interrupt can move a cycle of `tone()`: the rise that ends it comes late by up to
/// this, as the interrupt that toggles the pin waits for another to return.
const INTERRUPT_PS: u64 = 8_000_000;

/// Each full cycle of a pin's edges from `from` to before `until`, as its rise, fall and next
/// rise.
fn cycles(edges: &[Edge], from: u64, until: u64) -> Vec<(u64, u64, u64)> {
    let after: Vec<Edge> = edges
        .iter()
        .copied()
        .filter(|(at, _)| *at >= from && *at < until)
        .collect();
    after
        .windows(3)
        .filter(|w| w[0].1 && !w[1].1 && w[2].1)
        .map(|w| (w[0].0, w[1].0, w[2].0))
        .collect()
}

/// When a note that starts at `from` must read, from its pin's edges before `until`: the end
/// of its `nth` full cycle, rise to rise, whose high and low are each half the note's period
/// within 0.25% of the period, as edges no interrupt moved leave them, or whose high and low
/// repeat the cycle before within 0.25% of the period and whose period is the note's within
/// 0.5%, as PWM's do.
fn first_cycle(edges: &[Edge], from: u64, until: u64, hz: f64, nth: usize) -> Option<u64> {
    let period = 1e12 / hz;
    let cycles = cycles(edges, from, until);
    let tol = 0.0025 * period;
    let part = |(rise, fall, next): (u64, u64, u64)| ((fall - rise) as f64, (next - fall) as f64);
    (0..cycles.len())
        .filter(|&k| {
            let (high, low) = part(cycles[k]);
            let clean = (high - period / 2.0).abs() <= tol && (low - period / 2.0).abs() <= tol;
            let repeats = k > 0 && {
                let (h, l) = part(cycles[k - 1]);
                (high - h).abs() <= tol
                    && (low - l).abs() <= tol
                    && (high + low - period).abs() <= 2.0 * tol
            };
            clean || repeats
        })
        .nth(nth - 1)
        .map(|k| cycles[k].2)
}

/// Each pin's first cycles: a full cycle whose rise came after the pin was still for longer
/// than the cycle. Each is its period and the time from its end to the end of the pin's next
/// full cycle, or on to the pin's rest when none follows, while it may read.
fn first_cycles(edges: &BTreeMap<u8, Vec<Edge>>) -> Vec<(f64, u64, u64)> {
    let mut out = Vec::new();
    for own in edges.values() {
        for (k, w) in own.windows(3).enumerate() {
            let [(rise, true), (fall, false), (next, true)] = *w else {
                continue;
            };
            let still = k.checked_sub(1).map_or(u64::MAX, |b| rise - own[b].0);
            if still <= next - rise {
                continue;
            }
            let until = match own.get(k + 3..k + 5) {
                Some([(_, false), (end, true)]) => *end,
                _ => u64::MAX,
            };
            let _ = fall;
            out.push((1e12 / (next - rise) as f64, next, until));
        }
    }
    out
}

/// Checks each reading against the promise in `tone.rs`. At every sample the reading is 0,
/// the note now playing, the note before it, or the last note before it that played a full
/// cycle within 0.5% of its pitch, within 0.5%. `tone()` again at the same pitch is the same
/// note.
/// From the end of the note's first full cycle, as [`first_cycle`] finds it, to its last edge,
/// it is the note. A note within [`INTERRUPT_PS`] a cycle of the note before it on the same pin,
/// with no rest between, reads from the end of its second such cycle instead. A pin's first
/// cycle after it was still may read its own pitch until the pin's next cycle ends. A note
/// above 20 kHz is not heard, so there it is 0. 17 ms after the last edge on any pin it is 0.
/// Returns each sample that breaks the promise.
fn judge(
    events: &[(u64, Event)],
    edges: &BTreeMap<u8, Vec<Edge>>,
    reads: &[(u64, f64)],
) -> Vec<String> {
    judge_each(events, edges, reads)
        .into_iter()
        .filter_map(|(why, _)| why)
        .collect()
}

/// Why a reading breaks the promise, if it does, and the pitch of the note now playing and of
/// the note before it, if a note plays and the drive has not stopped.
type Verdict = (Option<String>, Option<(f64, f64)>);

/// The first build's readings, and whether each breaks the promise.
type Baseline = (Vec<(u64, f64)>, Vec<bool>);

/// For each reading, its [`Verdict`], as [`judge`] finds.
fn judge_each(
    events: &[(u64, Event)],
    edges: &BTreeMap<u8, Vec<Edge>>,
    reads: &[(u64, f64)],
) -> Vec<Verdict> {
    const REST: u64 = 17_000_000_000;
    // For each sounding event: its start, the next event's start, what it sounds as, when it
    // must read if it plays that long, and its last edge before the next event.
    struct Note {
        from: u64,
        to: u64,
        hz: f64,
        heard: Option<u64>,
        sounded: bool,
        last_edge: Option<u64>,
        event: Event,
    }
    // `tone()` again at the same pitch while it plays goes on without a break, so it is the
    // same note.
    let mut events = events.to_vec();
    events.dedup_by(|b, a| {
        let Event::Tone { pin, hz } = a.1 else {
            return false;
        };
        let own = edges.get(&pin).map(Vec::as_slice).unwrap_or(&[]);
        let playing = own
            .iter()
            .rev()
            .find(|(at, _)| *at < b.0)
            .is_some_and(|(at, _)| (b.0 - at) as f64 <= 1e12 / hz);
        b.1 == a.1 && playing
    });
    let mut notes: Vec<Note> = Vec::new();
    for (k, (start, event)) in events.iter().enumerate() {
        let Some(pin) = event.pin() else { continue };
        let to = events.get(k + 1).map_or(u64::MAX, |(at, _)| *at);
        let own = edges.get(&pin).map(Vec::as_slice).unwrap_or(&[]);
        // The drive changes at its first edge, which comes some microseconds after the mark.
        let from = &own
            .iter()
            .map(|(at, _)| *at)
            .find(|at| at >= start && *at < to)
            .unwrap_or(*start);
        // The note before on this pin, when the pin has not rested since.
        let still = own
            .iter()
            .rev()
            .find(|(at, _)| at < from)
            .is_none_or(|(at, _)| from - at > REST);
        let close = !still
            && notes
                .iter()
                .rev()
                .find(|n| n.event.pin() == Some(pin))
                .is_some_and(|n| {
                    let before = n.event.hz();
                    before > 0.0 && (1e12 / before - 1e12 / event.hz()).abs() <= INTERRUPT_PS as f64
                });
        let heard = first_cycle(own, *from, to, event.hz(), if close { 2 } else { 1 });
        // Whether it played a full cycle within 0.5% of its pitch, which can read.
        // A cycle that starts before the next event can end after it, as the timer's new
        // setting takes a toggle to show.
        let sounded = cycles(own, *from, to.saturating_add(100_000_000_000))
            .iter()
            .take_while(|&&(rise, _, _)| rise < to)
            .any(|&(rise, _, next)| {
                ((next - rise) as f64 - 1e12 / event.hz()).abs() <= 0.005e12 / event.hz()
            });
        let last_edge = own
            .iter()
            .filter(|(at, _)| *at >= *from && *at < to)
            .map(|(at, _)| *at)
            .next_back();
        notes.push(Note {
            from: *from,
            to,
            hz: if event.hz() > 20_000.0 {
                0.0
            } else {
                event.hz()
            },
            heard,
            sounded,
            last_edge,
            event: *event,
        });
    }
    let firsts = first_cycles(edges);
    let all: Vec<u64> = {
        let mut all: Vec<u64> = edges.values().flatten().map(|(at, _)| *at).collect();
        all.sort_unstable();
        all
    };
    let near = |got: f64, want: f64| (got - want).abs() <= 0.005 * want;
    let mut out = Vec::new();
    for &(now, got) in reads {
        let moved = all.partition_point(|at| *at <= now);
        let idle = moved == 0 || now - all[moved - 1] > REST;
        let cur = notes.iter().rposition(|n| n.from <= now);
        let first = || {
            firsts
                .iter()
                .any(|&(hz, from, until)| from <= now && now < until && near(got, hz))
        };
        let why = if idle {
            (got != 0.0).then(|| "the drive has stopped".to_string())
        } else if let Some(c) = cur {
            let note = &notes[c];
            let before = [
                c.checked_sub(1).map(|b| notes[b].hz),
                notes[..c].iter().rev().find(|n| n.sounded).map(|n| n.hz),
            ];
            let due = note.heard.is_some_and(|h| now >= h)
                && note.last_edge.is_some_and(|last| now <= last)
                && now < note.to;
            if due && !near(got, note.hz) {
                Some(format!("{:?} is due", note.event))
            } else if got != 0.0
                && !near(got, note.hz)
                && !before.iter().flatten().any(|b| near(got, *b))
                && !first()
            {
                Some(format!("{:?} plays, {before:?} before it", note.event))
            } else {
                None
            }
        } else {
            (got != 0.0 && !first()).then(|| "nothing has played".to_string())
        };
        let playing = cur
            .filter(|_| !idle)
            .map(|c| (notes[c].hz, c.checked_sub(1).map_or(0.0, |b| notes[b].hz)))
            .filter(|(hz, _)| *hz > 0.0);
        out.push((
            why.map(|why| format!("{:.3} ms read {got}: {why}", now as f64 / 1e9)),
            playing,
        ));
    }
    out
}

/// Plays the committed `melody` image's first `n` events, reads `@bz.hz` every 1 ms, and
/// checks each reading against the promise.
fn random_melodies(n: usize) {
    let played = play(image("melody"), n, 1_000_000_000, true);
    let events = melody(MELODY_SEED, played.starts.len());
    let events: Vec<(u64, Event)> = played.starts.iter().copied().zip(events).collect();
    let bad = judge(&events, &played.edges, &played.reads);
    let shown: Vec<&String> = bad.iter().take(40).collect();
    assert!(
        bad.is_empty(),
        "{} of {} readings break the rule:\n{shown:#?}",
        bad.len(),
        played.reads.len()
    );
}

/// The first 14 events of `melody` and the 300 ms after. `scripts/tone-cases.sh` plays more.
#[test]
fn random_melodies_read_only_the_notes_played() {
    random_melodies(14);
}

/// A case `scripts/tone-cases.sh` records: `melody` from a seed for a count of events, or a
/// sketch that plays a table of steps.
struct Case {
    name: String,
    image: Vec<u8>,
    melody: Option<(u32, usize)>,
}

impl Case {
    /// The case's first `n` events, or all of its table.
    fn events(&self, n: usize) -> Vec<Event> {
        match self.melody {
            Some((seed, _)) => melody(seed, n),
            None => table(&self.name),
        }
    }

    /// How many events it plays before its last 300 ms.
    fn count(&self) -> usize {
        match self.melody {
            Some((_, n)) => n,
            None => table(&self.name).len(),
        }
    }
}

/// The cases in `TONE_CASES`, such as `melody:2545F491:200,tone_cases`.
fn harness_cases() -> Vec<Case> {
    let list = std::env::var("TONE_CASES").unwrap_or_else(|_| {
        "melody:2545F491:200,melody:2545F491:600,melody:00000001:300,melody:12345678:300,\
         melody:A5A5A5A5:300,melody:CAFEBABE:300,melody:DEADBEEF:300,melody:0BADF00D:400,\
         melody:13579BDF:400,melody:27182818:400,melody:31415926:400,melody:600DCAFE:400,\
         melody:FEEDFACE:400,melody:C0FFEE11:300,melody:BEEF1234:300,melody:1F2E3D4C:300,\
         melody:7777AAAA:300,tone_cases,tone_stress"
            .to_string()
    });
    list.split(',')
        .map(|case| {
            let parts: Vec<&str> = case.split(':').collect();
            match parts[..] {
                ["melody", seed, n] => {
                    let seed = u32::from_str_radix(seed, 16).unwrap();
                    let n: usize = n.parse().unwrap();
                    Case {
                        name: format!("melody-{seed:08x}-{n}"),
                        image: melody_image(seed),
                        melody: Some((seed, n)),
                    }
                }
                [sketch @ ("tone_cases" | "tone_stress")] => Case {
                    name: sketch.to_string(),
                    image: image(sketch),
                    melody: None,
                },
                _ => panic!("no case {case}"),
            }
        })
        .collect()
}

fn harness_dir() -> PathBuf {
    PathBuf::from(std::env::var("TONE_CASES_DIR").expect("TONE_CASES_DIR names the folder"))
}

/// Records each case's events and edges to `TONE_CASES_DIR/<case>.edges`, for
/// `scripts/tone-cases.sh` to replay through `hz` and judge. With `TONE_CASES_LIVE` set, it also
/// plays each case on the circuit and keeps what this build's live session read every 1 ms as
/// `<case>.live.reads`, which the replay's readings at the same times should match.
#[test]
#[ignore = "a harness that scripts/tone-cases.sh runs"]
fn record_tone_cases() {
    use std::fmt::Write as _;
    let dir = harness_dir();
    std::fs::create_dir_all(&dir).unwrap();
    for case in harness_cases() {
        let name = &case.name;
        let live = dir.join(format!("{name}.live.reads"));
        if std::env::var_os("TONE_CASES_LIVE").is_some() && !live.exists() {
            let played = play(case.image.clone(), case.count(), 1_000_000_000, true);
            let mut out = String::new();
            for (at, hz) in played.reads {
                let _ = writeln!(out, "{at} {hz}");
            }
            std::fs::write(&live, out).unwrap();
        }
        let path = dir.join(format!("{name}.edges"));
        if path.exists() {
            continue;
        }
        // A step lists at most 20 edges, and the tables send on the serial port.
        let step = if case.melody.is_none() {
            100_000_000
        } else {
            250_000_000
        };
        let played = play(case.image.clone(), case.count(), step, false);
        let events = case.events(played.starts.len());
        assert!(
            events.len() >= played.starts.len(),
            "{name} marked more events than it has"
        );
        let mut out = String::new();
        for (at, event) in played.starts.iter().zip(&events) {
            let _ = match event {
                Event::Tone { pin, hz } => writeln!(out, "event {at} tone {pin} {hz}"),
                Event::Pwm { pin, duty, hz } => writeln!(out, "event {at} pwm {pin} {duty} {hz}"),
                Event::Rest => writeln!(out, "event {at} rest"),
            };
        }
        for (pin, edges) in &played.edges {
            for (at, high) in edges {
                let _ = writeln!(out, "edge {pin} {at} {}", u8::from(*high));
            }
        }
        let _ = writeln!(out, "end {}", played.end);
        std::fs::write(&path, out).unwrap();
        eprintln!("recorded {name}: {} events", played.starts.len());
    }
}

/// A recorded case: when each event began, and each pin's edges.
type Recorded = (Vec<(u64, Event)>, Edges);

/// Each pin's edges.
type Edges = BTreeMap<u8, Vec<Edge>>;

/// A recorded case: its events and edges.
fn read_case(path: &Path) -> Recorded {
    let text = std::fs::read_to_string(path).unwrap();
    let mut events = Vec::new();
    let mut edges: BTreeMap<u8, Vec<Edge>> = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        match f[..] {
            ["event", at, "tone", pin, hz] => events.push((
                at.parse().unwrap(),
                Event::Tone {
                    pin: pin.parse().unwrap(),
                    hz: hz.parse().unwrap(),
                },
            )),
            ["event", at, "pwm", pin, duty, hz] => events.push((
                at.parse().unwrap(),
                Event::Pwm {
                    pin: pin.parse().unwrap(),
                    duty: duty.parse().unwrap(),
                    hz: hz.parse().unwrap(),
                },
            )),
            ["event", at, "rest"] => events.push((at.parse().unwrap(), Event::Rest)),
            ["edge", pin, at, high] => edges
                .entry(pin.parse().unwrap())
                .or_default()
                .push((at.parse().unwrap(), high == "1")),
            _ => {}
        }
    }
    (events, edges)
}

/// Judges the readings `scripts/tone-cases.sh` replayed for each recorded case, in
/// `TONE_CASES_DIR/<case>.<build>.reads`, and prints how many break the promise, every 100 us
/// and every 1 ms, for each build in `TONE_CASES_BUILDS`. Against the first build it also
/// prints, for each other, the samples every 100 us that break the promise there but not in the
/// first, and those where the first reads the note now playing, and not the note before it,
/// and it does not.
#[test]
#[ignore = "a harness that scripts/tone-cases.sh runs"]
fn judge_tone_cases() {
    let dir = harness_dir();
    let builds = std::env::var("TONE_CASES_BUILDS").unwrap_or_else(|_| "base,this".to_string());
    let builds: Vec<&str> = builds.split(',').collect();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".edges").map(str::to_string)
        })
        .collect();
    names.sort();
    let mut table = format!("{:<26}", "case");
    for (k, build) in builds.iter().enumerate() {
        table += &format!(" | {build:>6} 100us {build:>6} 1ms");
        if k > 0 {
            table += &format!(" {:>6} {:>6}", "worse", "later");
        }
    }
    table += "\n";
    let near = |got: f64, want: f64| (got - want).abs() <= 0.005 * want;
    for name in names {
        let (events, edges) = read_case(&dir.join(format!("{name}.edges")));
        table += &format!("{name:<26}");
        let mut first: Option<Baseline> = None;
        for (k, build) in builds.iter().enumerate() {
            let path = dir.join(format!("{name}.{build}.reads"));
            let Ok(text) = std::fs::read_to_string(&path) else {
                table += &format!(" | {:>12} {:>10}", "-", "-");
                if k > 0 {
                    table += &format!(" {:>6} {:>6}", "-", "-");
                }
                continue;
            };
            let reads: Vec<(u64, f64)> = text
                .lines()
                .map(|line| {
                    let (at, hz) = line.split_once(' ').unwrap();
                    (at.parse().unwrap(), hz.parse().unwrap())
                })
                .collect();
            let each = judge_each(&events, &edges, &reads);
            let bad: Vec<String> = each.iter().filter_map(|(why, _)| why.clone()).collect();
            let ms: Vec<(u64, f64)> = reads
                .iter()
                .copied()
                .filter(|(at, _)| at % 1_000_000_000 == 0)
                .collect();
            let bad_ms = judge(&events, &edges, &ms);
            std::fs::write(dir.join(format!("{name}.{build}.bad")), bad.join("\n")).unwrap();
            table += &format!(" | {:>12} {:>10}", bad.len(), bad_ms.len());
            let flags: Vec<bool> = each.iter().map(|(why, _)| why.is_some()).collect();
            match &first {
                None if k == 0 => first = Some((reads, flags)),
                None => table += &format!(" {:>6} {:>6}", "-", "-"),
                Some((base, base_bad)) => {
                    let mut worse = Vec::new();
                    let mut later = Vec::new();
                    for (i, ((at, got), (why, playing))) in reads.iter().zip(&each).enumerate() {
                        let Some(&(_, was)) = base.get(i).filter(|(t, _)| t == at) else {
                            continue;
                        };
                        if why.is_some() && !base_bad[i] {
                            worse.push(why.clone().unwrap());
                        }
                        if let Some((hz, before)) = playing
                            && near(was, *hz)
                            && !near(was, *before)
                            && !near(*got, *hz)
                        {
                            later.push(format!(
                                "{:.3} ms read {got}, the first build {was}, for {hz}",
                                *at as f64 / 1e9
                            ));
                        }
                    }
                    std::fs::write(
                        dir.join(format!("{name}.{build}.worse")),
                        worse.join("\n") + "\n--- later\n" + &later.join("\n"),
                    )
                    .unwrap();
                    table += &format!(" {:>6} {:>6}", worse.len(), later.len());
                }
            }
        }
        table += "\n";
    }
    println!("{table}");
}

#[test]
fn a_drive_under_3_v_counts_until_its_last_pulse_ends() {
    // D8 drives the coil through 220 ohm. `cut` plays 440 Hz from 20 ms to 180 ms, and the
    // `khz` tone after it starts at 260 ms.
    let mut live = opened(
        "drive",
        r#""r1": { "type": "resistor-axial", "resistance": "220" },
    "bz": { "type": "buzzer-12mm" }"#,
        DIVIDER,
    );
    phase(&mut live, "cut");
    let before = drive_over_ps(&mut live);
    assert!(run(&mut live, "step 230ms").ok());
    let over = drive_over_ps(&mut live) - before;
    // The engine's next sample after the last pulse can be a step of 10 ms later.
    assert!(
        (155_000_000_000..=161_000_000_000).contains(&over),
        "160 ms of tone counted {over} ps"
    );
    // A snapshot counts a pulse still sounding up to it, so this one ends in the rest.
    assert!(run(&mut live, "step 20ms").ok());
    assert_eq!(drive_over_ps(&mut live) - before, over, "the rest counted");
}
