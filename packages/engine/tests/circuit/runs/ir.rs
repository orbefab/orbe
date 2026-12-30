//! Infrared remote and receiver circuit tests: NEC frame timing, receiver delay and stretch,
//! short press completion, repeats, two-key inhibition, quick double press, two receivers,
//! two overlapping remotes, power edge cases, and split/live-press parity.

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::name::{Name, Ref};
use orbe_engine::{DeviceEvent, Input, Planned, Session, Setting, Status};
use orbe_model::{Time, Value as FieldValue};
use serde_json::{Value, json};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

fn receiver(name: &str, vcc: &str, out: &str) -> Value {
    json!({
        "name": name,
        "kind": "ir_receiver",
        "pins": { "OUT": out, "GND": "gnd", "VCC": vcc },
        "pull_up_resistance": { "value": 30_000.0, "unit": "ohm" },
        "output_resistance": { "value": 100.0, "unit": "ohm" },
        "quiescent_current": { "value": 8e-4, "unit": "A" },
        "delay": { "value": 260e-6, "unit": "s" },
        "pulse_stretch": { "value": 50e-6, "unit": "s" },
        "ratings": {
            "supply_min": { "value": 2.7, "unit": "V" },
            "supply_max": { "value": 5.5, "unit": "V" },
            "supply_voltage": { "value": 6.0, "unit": "V" },
            "pin_margin": { "value": 0.3, "unit": "V" },
            "pin_current": { "value": 0.005, "unit": "A" }
        }
    })
}

fn remote(name: &str, address: u8, keys: &[(u64, u8, bool)]) -> Value {
    let keys: Vec<Value> = keys
        .iter()
        .map(|&(t_ps, code, down)| json!({ "t_ps": t_ps, "code": code, "down": down }))
        .collect();
    json!({
        "name": name,
        "kind": "ir_remote",
        "protocol": "nec",
        "address": address,
        "keys": keys
    })
}

fn source(volts: Value) -> Value {
    json!({ "name": "vsrc", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" }, "voltage": volts })
}

fn netlist(stop_ps: u64, max_step_ps: u64, nets: &[&str], parts: Vec<Value>) -> Value {
    json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop_ps, "max_step_ps": max_step_ps, "grid_ps": MS } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts
    })
}

/// Samples `#net.<out>` every `step_ps` up to `stop_ps` and returns `(t_ps, low)` transitions.
fn sample_edges(json: &Value, out_net: &str, step_ps: u64) -> (Vec<(u64, bool)>, Vec<Diagnostic>) {
    let bytes = serde_json::to_vec(json).unwrap();
    let mut session = Session::open_json(&bytes, &Blobs::new()).unwrap();
    let stop = json["analysis"]["transient"]["stop_ps"].as_u64().unwrap();
    let out: Ref = format!("#net.{out_net}").parse().unwrap();
    let mut edges = Vec::new();
    let mut last_low = false;
    let mut t = 0u64;
    while t <= stop {
        let status = session.advance_to(Time::from_ps(t));
        assert_ne!(status, Status::Faulted, "faulted at {t} ps");
        let v = session.probe().unwrap().get(&out).unwrap().get();
        let low = v < 1.0;
        if low != last_low {
            edges.push((t, low));
            last_low = low;
        }
        t = t.saturating_add(step_ps);
        if t > stop && t - step_ps < stop {
            t = stop;
        }
    }
    (edges, session.diagnostics().to_vec())
}

/// Decodes NEC data frames `(address, command)` and repeat count from `(t_ps, low)` edges.
fn decode_nec(edges: &[(u64, bool)]) -> (Vec<(u8, u8)>, usize) {
    let mut pulses = Vec::new();
    for pair in edges.chunks(2) {
        if let [(t0, true), (t1, false)] = *pair {
            pulses.push((t0, t1 - t0));
        }
    }
    let mut frames = Vec::new();
    let mut repeats = 0usize;
    let mut i = 0;
    while i < pulses.len() {
        let (t0, mark) = pulses[i];
        if (8_500 * US..=9_500 * US).contains(&mark) && i + 1 < pulses.len() {
            let space = pulses[i + 1].0 - (t0 + mark);
            if (1_800 * US..=2_600 * US).contains(&space) {
                repeats += 1;
                i += 2;
                continue;
            }
            if (4_000 * US..=5_000 * US).contains(&space) && i + 33 < pulses.len() {
                let mut word = 0u32;
                for b in 0..32 {
                    let (bt0, bmark) = pulses[i + 1 + b];
                    let bspace = pulses[i + 2 + b].0 - (bt0 + bmark);
                    if bspace > 1_100 * US {
                        word |= 1u32 << b;
                    }
                }
                let addr = (word & 0xFF) as u8;
                let inv_addr = ((word >> 8) & 0xFF) as u8;
                let cmd = ((word >> 16) & 0xFF) as u8;
                let inv_cmd = ((word >> 24) & 0xFF) as u8;
                assert_eq!(addr, !inv_addr, "address inverse mismatch");
                assert_eq!(cmd, !inv_cmd, "command inverse mismatch");
                frames.push((addr, cmd));
                i += 34;
                continue;
            }
        }
        i += 1;
    }
    (frames, repeats)
}

#[test]
fn short_press_mid_frame_finishes_complete_nec_frame_with_delay_and_stretch() {
    let nl = netlist(
        100 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            // Press k5 (0x1C) at 10 ms, release at 25 ms (middle of 68 ms frame).
            remote(
                "rem",
                0x00,
                &[(10 * MS, 0x1C, true), (25 * MS, 0x1C, false)],
            ),
        ],
    );
    let (edges, diags) = sample_edges(&nl, "out", 10 * US);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    // First falling edge at 10 ms + 1 us settle + 260 us delay = 10.261 ms (sampled at 10 us).
    assert_eq!(edges[0], (10_270 * US, true));
    // Header mark 9000 us + 50 us stretch = 9050 us -> ends at 19.311 ms (sampled at 19.320 ms).
    let hdr_mark = edges[1].0 - edges[0].0;
    assert!(
        (9_040 * US..=9_060 * US).contains(&hdr_mark),
        "hdr mark {hdr_mark}"
    );
    let (frames, repeats) = decode_nec(&edges);
    assert_eq!(frames, vec![(0x00, 0x1C)]);
    assert_eq!(repeats, 0);
}

#[test]
fn hold_emits_repeats_every_108ms() {
    let nl = netlist(
        350 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            // Hold CH- (0x45) for 260 ms -> 1 data frame + 2 repeats (at +108 ms and +216 ms).
            remote(
                "rem",
                0x00,
                &[(10 * MS, 0x45, true), (270 * MS, 0x45, false)],
            ),
        ],
    );
    let (edges, diags) = sample_edges(&nl, "out", 25 * US);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
    let (frames, repeats) = decode_nec(&edges);
    assert_eq!(frames, vec![(0x00, 0x45)]);
    assert_eq!(repeats, 2);
}

#[test]
fn two_keys_simultaneous_are_inhibited_and_mid_frame_blocks_repeats() {
    let nl_simul = netlist(
        100 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            // Two keys pressed 1 ps apart -> inhibited.
            remote(
                "rem",
                0x00,
                &[
                    (10 * MS, 0x1C, true),
                    (10 * MS + 10_000, 0x5A, true),
                    (60 * MS, 0x1C, false),
                    (60 * MS + 10_000, 0x5A, false),
                ],
            ),
        ],
    );
    let (edges, _) = sample_edges(&nl_simul, "out", 50 * US);
    assert!(
        edges.is_empty(),
        "simultaneous press must send nothing: {edges:?}"
    );

    let nl_mid = netlist(
        260 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            // Second key pressed at 30 ms while first is held -> first finishes, no repeats.
            remote(
                "rem",
                0x00,
                &[
                    (10 * MS, 0x1C, true),
                    (30 * MS, 0x5A, true),
                    (240 * MS, 0x1C, false),
                    (240 * MS + 10_000, 0x5A, false),
                ],
            ),
        ],
    );
    let (edges, _) = sample_edges(&nl_mid, "out", 50 * US);
    let (frames, repeats) = decode_nec(&edges);
    assert_eq!(frames, vec![(0x00, 0x1C)]);
    assert_eq!(repeats, 0);
}

#[test]
fn quick_double_press_sends_two_full_frames() {
    let nl = netlist(
        240 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            remote(
                "rem",
                0x00,
                &[
                    (10 * MS, 0x1C, true),
                    (25 * MS, 0x1C, false),
                    (80 * MS, 0x1C, true),
                    (95 * MS, 0x1C, false),
                ],
            ),
        ],
    );
    let (edges, _) = sample_edges(&nl, "out", 50 * US);
    let (frames, repeats) = decode_nec(&edges);
    assert_eq!(frames, vec![(0x00, 0x1C), (0x00, 0x1C)]);
    assert_eq!(repeats, 0);
}

#[test]
fn two_receivers_both_receive_and_two_remotes_overlap_as_light() {
    let nl = netlist(
        100 * MS,
        10 * MS,
        &["gnd", "vcc", "out1", "out2"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx1", "vcc", "out1"),
            receiver("rx2", "vcc", "out2"),
            remote(
                "rem1",
                0x00,
                &[(10 * MS, 0x0C, true), (20 * MS, 0x0C, false)],
            ),
            // Second remote starts 4 ms into rem1's 9 ms header -> merged header is 13 ms!
            remote(
                "rem2",
                0x00,
                &[(14 * MS, 0x18, true), (24 * MS, 0x18, false)],
            ),
        ],
    );
    let (e1, _) = sample_edges(&nl, "out1", 25 * US);
    let (e2, _) = sample_edges(&nl, "out2", 25 * US);
    assert_eq!(e1, e2, "both receivers must see the same room light");
    // Merged leading pulse spans 10 ms to 23 ms -> ~13.05 ms low pulse.
    let first_low = e1[1].0 - e1[0].0;
    assert!(
        (12_900 * US..=13_200 * US).contains(&first_low),
        "expected ~13.05 ms overlapped pulse, got {first_low} ps"
    );
}

#[test]
fn power_edge_cases_unpowered_ramps_and_sag_recovery() {
    // 1. Unpowered at t = 0: stays dead, zero warnings.
    let nl_off = netlist(
        90 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 0.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            remote(
                "rem",
                0x00,
                &[(10 * MS, 0x1C, true), (20 * MS, 0x1C, false)],
            ),
        ],
    );
    let (edges, diags) = sample_edges(&nl_off, "out", 500 * US);
    assert!(
        diags.is_empty(),
        "unpowered at t=0 must not warn: {diags:?}"
    );
    // Unpowered OUT sits at 0 V (no pull-up drive), never rises.
    assert_eq!(edges, vec![(0, true)]);

    // 2. Clean power-up ramp 0 -> 5 V at fine and coarse steps: silent.
    for max_step in [500 * US, 5 * MS] {
        let nl_ramp = netlist(
            40 * MS,
            max_step,
            &["gnd", "vcc", "out"],
            vec![
                source(json!({
                    "kind": "steps",
                    "initial": { "value": 0.0, "unit": "V" },
                    "events": [
                        { "t_ps": 2 * MS, "level": { "value": 1.5, "unit": "V" } },
                        { "t_ps": 4 * MS, "level": { "value": 3.0, "unit": "V" } },
                        { "t_ps": 6 * MS, "level": { "value": 5.0, "unit": "V" } }
                    ]
                })),
                receiver("rx", "vcc", "out"),
            ],
        );
        let (_, diags) = sample_edges(&nl_ramp, "out", 2 * MS);
        assert!(
            diags.is_empty(),
            "clean ramp should be silent at step {max_step}: {diags:?}"
        );
    }

    // 3. Supply sag below 2.43 V warns rating.supply_low and recovers cleanly.
    let nl_sag = netlist(
        220 * MS,
        5 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({
                "kind": "steps",
                "initial": { "value": 5.0, "unit": "V" },
                "events": [
                    { "t_ps": 10 * MS, "level": { "value": 2.0, "unit": "V" } },
                    { "t_ps": 90 * MS, "level": { "value": 5.0, "unit": "V" } }
                ]
            })),
            receiver("rx", "vcc", "out"),
            remote(
                "rem",
                0x00,
                &[
                    (15 * MS, 0x0C, true),
                    (30 * MS, 0x0C, false),
                    (110 * MS, 0x18, true),
                    (125 * MS, 0x18, false),
                ],
            ),
        ],
    );
    let (edges, diags) = sample_edges(&nl_sag, "out", 50 * US);
    assert!(
        diags.iter().any(|d| d.code() == "rating.supply_low"),
        "expected rating.supply_low, got {diags:?}"
    );
    let (frames, _) = decode_nec(&edges);
    // First frame occurred during sag (lost); second frame after recovery is decoded cleanly.
    assert_eq!(frames, vec![(0x00, 0x18)]);
}

#[test]
fn split_steps_and_live_presses_match_scheduled_batch_bit_for_bit() {
    let batch = netlist(
        220 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            remote(
                "rem",
                0x00,
                &[(15 * MS, 0x1C, true), (150 * MS, 0x1C, false)],
            ),
        ],
    );
    let live = netlist(
        220 * MS,
        10 * MS,
        &["gnd", "vcc", "out"],
        vec![
            source(json!({ "value": 5.0, "unit": "V" })),
            receiver("rx", "vcc", "out"),
            remote("rem", 0x00, &[]),
        ],
    );

    let key_input = |at: u64, down: bool| Input {
        part: Name::new("rem").unwrap(),
        at: Time::from_ps(at),
        setting: Setting::Event(DeviceEvent {
            name: "key".into(),
            fields: vec![
                ("code".into(), FieldValue::Int(0x1C)),
                ("down".into(), FieldValue::Bool(down)),
            ],
        }),
    };

    let b_bytes = serde_json::to_vec(&batch).unwrap();
    let l_bytes = serde_json::to_vec(&live).unwrap();
    let mut sb = Session::open_json(&b_bytes, &Blobs::new()).unwrap();
    let mut sl = Session::open_json(&l_bytes, &Blobs::new()).unwrap();
    sl.declare(&[
        Planned::Input(key_input(15 * MS, true)),
        Planned::Input(key_input(150 * MS, false)),
    ]);

    let out: Ref = "#net.out".parse().unwrap();
    // Advance across step boundaries (including mid-frame and mid-hold).
    for ms in (1..=220).step_by(5) {
        let t = ms * MS;
        if ms == 16 {
            assert_eq!(sl.advance_to(Time::from_ps(15 * MS)), Status::Running);
            assert_eq!(
                sl.apply(&key_input(15 * MS, true)).unwrap().at,
                Time::from_ps(15 * MS)
            );
        }
        if ms == 151 {
            assert_eq!(sl.advance_to(Time::from_ps(150 * MS)), Status::Running);
            assert_eq!(
                sl.apply(&key_input(150 * MS, false)).unwrap().at,
                Time::from_ps(150 * MS)
            );
        }
        sb.advance_to(Time::from_ps(t));
        sl.advance_to(Time::from_ps(t));
        let vb = sb.probe().unwrap().get(&out).unwrap().get();
        let vl = sl.probe().unwrap().get(&out).unwrap().get();
        assert_eq!(
            vb.to_bits(),
            vl.to_bits(),
            "mismatch at {ms} ms: {vb} vs {vl}"
        );
    }
    assert_eq!(sb.diagnostics(), sl.diagnostics());
}
