//! Record routing: a `Pulses` or `Spi` record stops the run with `chip.link_unsupported` on the
//! first record whose line, its net and the nets it reaches through resistors, holds anything
//! other than the sender's pin, a part that takes that record kind on that pin, or a resistor.
//! A taker that would not read a record's high or low, through the line's resistors, as that
//! level warns `chip.link_levels` once per input and level, does not take the record, and the
//! run goes on, as a full-physics run of the same line does. A line that passes both reads as
//! a source stepping the same train through the same resistors does.

use std::sync::Arc;

use orbe_model::Time;

use crate::blob::Blobs;
use crate::diagnostic::{Diagnostic, LinkKind, LinkLevel, LinkLevels, LinkLimit};
use crate::name::{Name, Ref};
use crate::netlist::Netlist;
use crate::session::{BUDGET, Session, Status};

use super::active::{US, capacitor, circuit, resistor};
use super::fixtures::open;
use super::spi::{jedec_id_program, jedec_id_spi3_program};

const STOP: u64 = 30 * US;

const STAGE: &str = r#"{
    "high_drop": { "value": 0.0, "unit": "V" },
    "high_resistance": { "value": 25.0, "unit": "ohm" },
    "low_drop": { "value": 0.0, "unit": "V" },
    "low_resistance": { "value": 25.0, "unit": "ohm" }
}"#;

const THRESHOLD: &str = r#"{
    "low": { "value": 0.3, "unit": "1" },
    "high": { "value": 0.7, "unit": "1" }
}"#;

fn pulses_replay(name: &str, out: &str, at: u64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "pulses_replay",
          "pins": {{ "VCC": "vcc", "GND": "gnd", "OUT": "{out}" }},
          "idle": false, "output": {STAGE},
          "events": [{{ "t_ps": {at}, "pulses": [{{ "level": true, "ps": 400000 }}, {{ "level": false, "ps": 850000 }}] }}] }}"#
    )
}

fn ws2812(name: &str, din: &str, dout: Option<&str>) -> String {
    let pins = match dout {
        Some(dout) => format!(r#""VCC": "vcc", "GND": "gnd", "DIN": "{din}", "DOUT": "{dout}""#),
        None => format!(r#""VCC": "vcc", "GND": "gnd", "DIN": "{din}""#),
    };
    let dout_field = match dout {
        Some(_) => format!(
            r#", "dout": {{ "delay": {{ "value": 100000, "unit": "ps" }}, "output": {STAGE} }}"#
        ),
        None => String::new(),
    };
    format!(
        r#"{{ "name": "{name}", "kind": "ws2812", "pins": {{ {pins} }},
          "leds": 1, "input_threshold": {THRESHOLD}{dout_field} }}"#
    )
}

fn run_session(netlist: &Netlist) -> Session {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(STOP));
    session
}

/// T1H and T1L, then T0H and T0L, inside the WS2812 sheet's windows.
const ONE: (u64, u64) = (800_000, 450_000);
const ZERO: (u64, u64) = (400_000, 850_000);
/// Past the train's end and the 280 us reset low that latches it.
const LATCH_STOP: u64 = 400 * US;

/// `colour`, green then red then blue, as WS2812 bits from `5 us`.
fn colour_train(colour: [u8; 3]) -> Vec<(bool, u64)> {
    colour
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |k| byte & (1 << k) != 0))
        .flat_map(|one| {
            let (high, low) = if one { ONE } else { ZERO };
            [(true, high), (false, low)]
        })
        .collect()
}

/// A `pulses_replay` that sends `train` from `5 us` on `out` through `STAGE`.
fn colour_replay(out: &str, train: &[(bool, u64)]) -> String {
    colour_replays(out, train, &[5 * US])
}

/// A `pulses_replay` that sends `train` from each of `starts` on `out` through `STAGE`.
fn colour_replays(out: &str, train: &[(bool, u64)], starts: &[u64]) -> String {
    let pulses: Vec<String> = train
        .iter()
        .map(|&(level, ps)| format!(r#"{{ "level": {level}, "ps": {ps} }}"#))
        .collect();
    let events: Vec<String> = starts
        .iter()
        .map(|t| format!(r#"{{ "t_ps": {t}, "pulses": [{}] }}"#, pulses.join(", ")))
        .collect();
    format!(
        r#"{{ "name": "rp1", "kind": "pulses_replay",
          "pins": {{ "VCC": "vcc", "GND": "gnd", "OUT": "{out}" }},
          "idle": false, "output": {STAGE},
          "events": [{}] }}"#,
        events.join(", ")
    )
}

/// The same `train` as the steps of a source on `src`, 0 V then 5 V for each high, in full
/// physics. A 25 ohm resistor from `src` to `out` stands for `STAGE`.
fn colour_source(train: &[(bool, u64)]) -> [String; 2] {
    colour_source_from(train, 5 * US, 5.0)
}

/// [`colour_source`] from `start`, with each high at `high` volts.
fn colour_source_from(train: &[(bool, u64)], start: u64, high: f64) -> [String; 2] {
    let mut t = start;
    let steps: Vec<String> = train
        .iter()
        .map(|&(level, ps)| {
            let volts = if level { high } else { 0.0 };
            let step =
                format!(r#"{{ "t_ps": {t}, "level": {{ "value": {volts:?}, "unit": "V" }} }}"#);
            t += ps;
            step
        })
        .collect();
    [
        format!(
            r#"{{ "name": "v2", "kind": "voltage_source", "pins": {{ "p": "src", "n": "gnd" }},
              "voltage": {{ "kind": "steps", "initial": {{ "value": 0.0, "unit": "V" }},
                "events": [{}] }} }}"#,
            steps.join(", ")
        ),
        resistor("r0", "src", "out", 25.0),
    ]
}

/// The colours a chain latched, and when it last latched.
type Latched = (Vec<[u8; 3]>, Option<Time>);

/// The colour `px1` latched by `LATCH_STOP`, and when, from a run that reached its end.
fn latched(netlist: &Netlist) -> Latched {
    latched_by(netlist, "px1").0
}

/// The colour `chain` latched by `LATCH_STOP`, and when, and the warnings of the run, which
/// reached its end.
fn latched_by(netlist: &Netlist, chain: &str) -> (Latched, Vec<Diagnostic>) {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(LATCH_STOP));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let leds = session.leds(&Name::new(chain).unwrap()).expect("a chain");
    ((leds.chain().pixels, leds.latched()), session.diagnostics())
}

/// The `chip.link_levels` warnings among `diagnostics`.
fn link_levels(diagnostics: &[Diagnostic]) -> Vec<&LinkLevels> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| match diagnostic {
            Diagnostic::ChipLinkLevels(levels) => Some(levels.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
fn pulses_through_a_series_resistor_latch_what_a_stepped_source_latches() {
    let train = colour_train([0x12, 0x34, 0x56]);
    let records = circuit(
        LATCH_STOP,
        &["out", "din"],
        &[
            colour_replay("out", &train),
            resistor("r1", "out", "din", 330.0),
            ws2812("px1", "din", None),
        ],
    );
    let [source, stage] = colour_source(&train);
    let physics = circuit(
        LATCH_STOP,
        &["src", "out", "din"],
        &[
            source,
            stage,
            resistor("r1", "out", "din", 330.0),
            ws2812("px1", "din", None),
        ],
    );
    let (pixels, at) = latched(&records);
    assert_eq!(pixels, vec![[0x12, 0x34, 0x56]]);
    assert!(at.is_some());
    assert_eq!(latched(&physics), (pixels, at));
}

#[test]
fn pulses_whose_high_a_pull_down_holds_under_vih_warn_once_and_latch_nothing() {
    // 5 V through the 25 ohm stage into 10 ohm to ground: 5 * 10 / 35 = 1.43 V, under the
    // pixel's 0.7 * 5 = 3.5 V. Two frames, 200 us apart, warn once.
    let train = colour_train([0x12, 0x34, 0x56]);
    let starts = [5 * US, 200 * US];
    let records = circuit(
        LATCH_STOP,
        &["din"],
        &[
            colour_replays("din", &train, &starts),
            resistor("rpd", "din", "gnd", 10.0),
            ws2812("px1", "din", None),
        ],
    );
    let (got, diagnostics) = latched_by(&records, "px1");
    assert_eq!(got, (vec![[0, 0, 0]], None));
    let end = 5 * US + train.iter().map(|&(_, ps)| ps).sum::<u64>();
    let [levels] = link_levels(&diagnostics)[..] else {
        panic!("expected one ChipLinkLevels, got {diagnostics:?}");
    };
    let LinkLevels {
        pin,
        other,
        net,
        at,
        peripheral,
        kind,
        level,
        volts,
        limit,
        limit_volts,
    } = levels;
    assert_eq!(pin.to_string(), "#rp1.pin.OUT");
    assert_eq!(other.to_string(), "#px1.pin.DIN");
    assert_eq!(net.to_string(), "#net.din");
    assert_eq!(*at, Time::from_ps(end));
    assert_eq!(*peripheral, "pulses_replay");
    assert_eq!(*kind, LinkKind::Pulses);
    assert_eq!(*level, LinkLevel::High);
    assert_eq!(*limit, LinkLimit::Vih);
    assert!((volts - 5.0 * 10.0 / 35.0).abs() < 1e-6, "{volts}");
    assert!((limit_volts - 3.5).abs() < 1e-9, "{limit_volts}");
    let warning = Diagnostic::ChipLinkLevels(Box::new(levels.clone()));
    let message = warning.message_with(&|r| r.to_string());
    assert!(message.contains("so it ignores the data"), "{message}");
    // An `accept` covers it by the pixel's pin, not by the sender's, which every pixel on the
    // line shares.
    assert_eq!(warning.subjects(), std::slice::from_ref(other));
    // The same trains stepped through the same 25 ohm into the same 10 ohm in full physics.
    let [source, stage] = colour_source(&train);
    let physics = circuit(
        LATCH_STOP,
        &["src", "out"],
        &[
            source,
            stage,
            resistor("rpd", "out", "gnd", 10.0),
            ws2812("px1", "out", None),
        ],
    );
    assert_eq!(latched(&physics), (vec![[0, 0, 0]], None));
}

#[test]
fn a_taker_behind_a_pull_down_ignores_what_a_taker_on_the_pin_latches() {
    // The pin's net reads 5 * 340 / 365 = 4.66 V, over 3.5 V. Behind 330 ohm into 10 ohm to
    // ground, px2 reads 5 * 10 / 365 = 0.137 V.
    let train = colour_train([0x12, 0x34, 0x56]);
    let netlist = circuit(
        LATCH_STOP,
        &["out", "din2"],
        &[
            colour_replay("out", &train),
            ws2812("px1", "out", None),
            resistor("r1", "out", "din2", 330.0),
            resistor("rpd", "din2", "gnd", 10.0),
            ws2812("px2", "din2", None),
        ],
    );
    let ((pixels, at), diagnostics) = latched_by(&netlist, "px1");
    assert_eq!(pixels, vec![[0x12, 0x34, 0x56]]);
    assert!(at.is_some());
    assert_eq!(latched_by(&netlist, "px2").0, (vec![[0, 0, 0]], None));
    let [levels] = link_levels(&diagnostics)[..] else {
        panic!("expected one ChipLinkLevels, got {diagnostics:?}");
    };
    assert_eq!(levels.other.to_string(), "#px2.pin.DIN");
    assert_eq!(levels.net.to_string(), "#net.din2");
    assert_eq!(
        (levels.level, levels.limit),
        (LinkLevel::High, LinkLimit::Vih)
    );
}

/// 5 V through the 25 ohm stage into 37.5 ohm to ground: 3.0 V, under the pixels' 3.5 V. Both
/// inputs on the one net warn, each at the first of the two frames alone.
#[test]
fn two_takers_on_one_net_each_warn_once() {
    let train = colour_train([0x12, 0x34, 0x56]);
    let netlist = circuit(
        LATCH_STOP,
        &["din"],
        &[
            colour_replays("din", &train, &[5 * US, 200 * US]),
            resistor("rpd", "din", "gnd", 37.5),
            ws2812("px1", "din", None),
            ws2812("px2", "din", None),
        ],
    );
    let (_, diagnostics) = latched_by(&netlist, "px1");
    let end = Time::from_ps(5 * US + train.iter().map(|&(_, ps)| ps).sum::<u64>());
    let found: Vec<(String, Time)> = link_levels(&diagnostics)
        .iter()
        .map(|levels| (levels.other.to_string(), levels.at))
        .collect();
    assert_eq!(
        found,
        [
            ("#px1.pin.DIN".to_string(), end),
            ("#px2.pin.DIN".to_string(), end)
        ]
    );
}

/// On the same 3.0 V high, `px1` is a typical part that switches at 2.5 V, so it takes the
/// frame with a `chip.input_level` note. `px2`, on the same net, reads a high only over 3.5 V,
/// and its `chip.link_levels` problem still shows.
#[test]
fn a_margin_note_on_one_taker_leaves_another_takers_problem_on_the_same_net() {
    let typical = r#""unit": "1", "typical": { "value": 0.5, "unit": "1" } }"#;
    let netlist = circuit(
        LATCH_STOP,
        &["din"],
        &[
            colour_replay("din", &colour_train([0x12, 0x34, 0x56])),
            resistor("rpd", "din", "gnd", 37.5),
            ws2812("px1", "din", None).replace(r#""unit": "1" }"#, typical),
            ws2812("px2", "din", None),
        ],
    );
    let ((pixels, _), diagnostics) = latched_by(&netlist, "px1");
    assert_eq!(pixels, vec![[0x12, 0x34, 0x56]]);
    let found: Vec<(&str, Vec<String>)> = diagnostics
        .iter()
        .map(|d| (d.code(), d.subjects().iter().map(Ref::to_string).collect()))
        .collect();
    assert_eq!(
        found,
        [
            ("chip.input_level", vec!["#px1.pin.DIN".to_string()]),
            ("chip.link_levels", vec!["#px2.pin.DIN".to_string()]),
        ]
    );
}

#[test]
fn pulses_whose_low_a_pull_up_holds_over_vil_warn_and_run_on() {
    // 5 V through 10 ohm against the 25 ohm low stage: 5 * 25 / 35 = 3.57 V, over 1.5 V.
    let netlist = circuit(
        STOP,
        &["din"],
        &[
            pulses_replay("rp1", "din", 5 * US),
            resistor("rpu", "din", "vcc", 10.0),
            ws2812("px1", "din", None),
        ],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let diagnostics = session.diagnostics();
    let [levels] = link_levels(&diagnostics)[..] else {
        panic!("expected one ChipLinkLevels, got {diagnostics:?}");
    };
    assert_eq!(
        (levels.level, levels.limit),
        (LinkLevel::Low, LinkLimit::Vil)
    );
    assert!(
        (levels.volts - 5.0 * 25.0 / 35.0).abs() < 1e-6,
        "{}",
        levels.volts
    );
}

#[test]
fn pulses_with_pull_up_and_pull_down_resistors_still_succeeds() {
    let netlist = circuit(
        STOP,
        &["din"],
        &[
            pulses_replay("rp1", "din", 5 * US),
            resistor("rpu", "din", "vcc", 10_000.0),
            resistor("rpd", "din", "gnd", 10_000.0),
            ws2812("px1", "din", None),
        ],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Stopped);
    assert_eq!(session.fault(), None);
}

#[test]
fn pulses_with_a_capacitor_to_ground_faults() {
    let netlist = circuit(
        STOP,
        &["din"],
        &[
            pulses_replay("rp1", "din", 5 * US),
            capacitor("c1", "din", 1e-9),
            ws2812("px1", "din", None),
        ],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Faulted);
    assert!(matches!(
        session.fault(),
        Some(Diagnostic::ChipLinkUnsupported {
            other,
            kind: LinkKind::Pulses,
            ..
        }) if other.to_string() == "#c1.pin.a"
    ));
}

/// A record the stop cuts on a line with a capacitor ends the run with `chip.link_unsupported`
/// at the stop, as the same record ending before it does, and the pixel takes none of it.
#[test]
fn a_record_cut_at_the_stop_on_a_line_with_a_capacitor_faults() {
    let mut train = colour_train([0x12, 0x34, 0x56]);
    // The reset low runs past the stop, so the record is still in flight there.
    train.push((false, 500 * US));
    let netlist = |parts: &[String]| {
        let mut all = vec![colour_replay("din", &train), ws2812("px1", "din", None)];
        all.extend_from_slice(parts);
        circuit(LATCH_STOP, &["din"], &all)
    };
    let (pixels, _) = latched(&netlist(&[]));
    assert_eq!(pixels, vec![[0x12, 0x34, 0x56]], "the cut record latches");
    let mut session = open(
        &netlist(&[capacitor("c1", "din", 1e-9)]),
        Vec::new(),
        BUDGET,
    );
    session.advance_to(Time::from_ps(LATCH_STOP));
    assert_eq!(session.status(), Status::Faulted);
    assert!(
        matches!(
            session.fault(),
            Some(Diagnostic::ChipLinkUnsupported {
                other,
                at,
                kind: LinkKind::Pulses,
                ..
            }) if other.to_string() == "#c1.pin.a" && *at == Time::from_ps(LATCH_STOP)
        ),
        "{:?}",
        session.fault()
    );
    let leds = session.leds(&Name::new("px1").unwrap()).unwrap();
    assert_eq!(
        (leds.chain().pixels, leds.latched()),
        (vec![[0, 0, 0]], None)
    );
}

#[test]
fn ws2812_relayed_dout_through_a_series_resistor_reaches_the_next_pixel() {
    // 25 bits: 24 for px1, 1 relayed on DOUT.
    let mut pulses = Vec::new();
    for _ in 0..25 {
        pulses.push(r#"{ "level": true, "ps": 400000 }"#);
        pulses.push(r#"{ "level": false, "ps": 850000 }"#);
    }
    let rp1 = format!(
        r#"{{ "name": "rp1", "kind": "pulses_replay",
          "pins": {{ "VCC": "vcc", "GND": "gnd", "OUT": "din1" }},
          "idle": false, "output": {STAGE},
          "events": [{{ "t_ps": {}, "pulses": [{}] }}] }}"#,
        US,
        pulses.join(", ")
    );
    let netlist = circuit(
        100 * US,
        &["din1", "dout1", "din2"],
        &[
            rp1,
            ws2812("px1", "din1", Some("dout1")),
            resistor("r1", "dout1", "din2", 330.0),
            ws2812("px2", "din2", None),
        ],
    );
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(100 * US));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    assert_eq!(session.fault(), None);
}

fn s3_spi_netlist(
    extra_nets: &[&str],
    gpio10: &str,
    gpio11: &str,
    gpio12: &str,
    gpio13: &str,
    extra_parts: &[String],
) -> Netlist {
    s3_spi_netlist_with(
        jedec_id_program().elf(),
        extra_nets,
        gpio10,
        gpio11,
        gpio12,
        gpio13,
        extra_parts,
    )
}

fn s3_spi_netlist_with(
    elf: Vec<u8>,
    extra_nets: &[&str],
    gpio10: &str,
    gpio11: &str,
    gpio12: &str,
    gpio13: &str,
    extra_parts: &[String],
) -> Netlist {
    s3_spi_netlist_until(
        20 * US,
        elf,
        extra_nets,
        [gpio10, gpio11, gpio12, gpio13],
        extra_parts,
    )
}

/// [`s3_spi_netlist_with`] whose run stops at `stop`, with GPIO10 to GPIO13 on `gpios`.
fn s3_spi_netlist_until(
    stop: u64,
    elf: Vec<u8>,
    extra_nets: &[&str],
    [gpio10, gpio11, gpio12, gpio13]: [&str; 4],
    extra_parts: &[String],
) -> Netlist {
    let mut blobs = Blobs::new();
    let bytes = elf.len();
    let sha256 = blobs.add(Arc::from(elf));
    let ohm = |value: f64| format!(r#"{{ "value": {value:?}, "unit": "ohm" }}"#);
    let mut nets = vec!["gnd", "vdd", "cs", "mosi", "sclk", "miso", "ok"];
    nets.extend_from_slice(extra_nets);
    let nets_json: Vec<String> = nets.iter().map(|n| format!(r#""{n}""#)).collect();
    let mut parts = vec![
        r#"{ "name": "v1", "kind": "voltage_source", "pins": { "p": "vdd", "n": "gnd" },
          "voltage": { "value": 3.3, "unit": "V" } }"#
            .to_string(),
        format!(
            r#"{{ "name": "u1", "kind": "esp32s3",
              "pins": {{ "VCC": "vdd", "GND": "gnd", "GPIO10": "{gpio10}", "GPIO11": "{gpio11}",
                        "GPIO12": "{gpio12}", "GPIO13": "{gpio13}", "GPIO21": "ok" }},
              "firmware": {{ "elf": {{ "sha256": "{sha256}", "bytes": {bytes} }} }},
              "output": {{ "high_drop": {{ "value": 0.0, "unit": "V" }}, "high_resistance": {r},
                          "low_drop": {{ "value": 0.0, "unit": "V" }}, "low_resistance": {r} }},
              "pull_up_resistance": {pull},
              "leakage_resistance": {leak},
              "input_threshold": {{ "low": {{ "value": 0.25, "unit": "1" }},
                                   "high": {{ "value": 0.75, "unit": "1" }} }} }}"#,
            r = ohm(17.0),
            pull = ohm(45e3),
            leak = ohm(66e6),
        ),
    ];
    parts.extend(extra_parts.iter().cloned());
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {US}, "grid_ps": {US} }} }},
          "ground": "gnd",
          "nets": [{nets}],
          "parts": [{parts}]
        }}"#,
        nets = nets_json.join(", "),
        parts = parts.join(", "),
    );
    crate::netlist::parse_with(json.as_bytes(), &blobs).unwrap()
}

#[test]
fn s3_spi2_mosi_shorted_to_miso_faults_at_the_first_record() {
    let netlist = s3_spi_netlist(&[], "cs", "mosi", "sclk", "mosi", &[]);
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Faulted);
    let Some(Diagnostic::ChipLinkUnsupported {
        pin,
        other,
        peripheral,
        kind,
        ..
    }) = session.fault()
    else {
        panic!("expected ChipLinkUnsupported, got {:?}", session.fault());
    };
    assert_eq!(pin.to_string(), "#u1.pin.GPIO11");
    assert_eq!(other.to_string(), "#u1.pin.GPIO13");
    assert_eq!(*peripheral, "SPI2");
    assert_eq!(*kind, LinkKind::Spi);
}

#[test]
fn s3_spi2_into_hc595_faults_at_the_first_record() {
    let hc595 = format!(
        r#"{{ "name": "sr1", "kind": "hc595",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "SER": "mosi", "SRCLK": "sclk", "RCLK": "cs",
                    "OE": "gnd", "SRCLR": "vdd",
                    "QA": "qa", "QB": "qb", "QC": "qc", "QD": "qd",
                    "QE": "qe", "QF": "qf", "QG": "qg", "QH": "qh", "QHp": "qhp" }},
          "output": {STAGE}, "serial_output": {STAGE}, "input_threshold": {THRESHOLD},
          "ratings": {{ "pin_current": null, "supply_current": null, "input_margin": null, "output_margin": null }} }}"#
    );
    let netlist = s3_spi_netlist(
        &["qa", "qb", "qc", "qd", "qe", "qf", "qg", "qh", "qhp"],
        "cs",
        "mosi",
        "sclk",
        "miso",
        &[hc595],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Faulted);
    let Some(Diagnostic::ChipLinkUnsupported {
        pin,
        other,
        peripheral,
        kind,
        ..
    }) = session.fault()
    else {
        panic!("expected ChipLinkUnsupported, got {:?}", session.fault());
    };
    assert_eq!(pin.to_string(), "#u1.pin.GPIO10");
    assert_eq!(other.to_string(), "#sr1.pin.RCLK");
    assert_eq!(*peripheral, "SPI2");
    assert_eq!(*kind, LinkKind::Spi);
    let message = session.fault().unwrap().message_with(&|r| r.to_string());
    assert!(
        message.contains("does not take SPI records there")
            && message.contains("use shiftOut or bit-banged SPI instead"),
        "{message}"
    );
}

#[test]
fn s3_spi2_wired_straight_to_st77916_with_pull_up_succeeds() {
    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st77916",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "mosi", "D1": "miso", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" }},
          "output": {STAGE}, "input_threshold": {THRESHOLD} }}"#
    );
    let pull = r#"{ "name": "rcs", "kind": "resistor", "pins": { "a": "cs", "b": "vdd" },
        "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } }"#
        .to_string();
    let netlist = s3_spi_netlist(
        &["d2", "d3", "te"],
        "cs",
        "mosi",
        "sclk",
        "miso",
        &[panel, pull],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Stopped);
    assert_eq!(session.fault(), None);
}

/// An ST77916 on SPI2 with `ohm` in series on CS, SCLK and MOSI: the run's status and its
/// warnings.
fn s3_spi2_into_st77916_through(ohm: Option<f64>) -> (Status, Vec<Diagnostic>) {
    s3_spi2_into_st77916_with(ohm, &[])
}

/// An ST77916 on SPI2 with `ohm` in series on CS, SCLK and MOSI, and `extra` parts: the run's
/// status and its warnings.
fn s3_spi2_into_st77916_with(ohm: Option<f64>, extra: &[String]) -> (Status, Vec<Diagnostic>) {
    let (cs, sclk, d0) = if ohm.is_some() {
        ("cs_p", "sclk_p", "mosi_p")
    } else {
        ("cs", "sclk", "mosi")
    };
    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st77916",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "{cs}", "SCLK": "{sclk}",
                    "D0": "{d0}", "D1": "miso", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" }},
          "output": {STAGE}, "input_threshold": {THRESHOLD} }}"#
    );
    let mut parts = vec![panel];
    if let Some(ohm) = ohm {
        parts.push(resistor("rcs", "cs", "cs_p", ohm));
        parts.push(resistor("rsclk", "sclk", "sclk_p", ohm));
        parts.push(resistor("rmosi", "mosi", "mosi_p", ohm));
    }
    parts.extend(extra.iter().cloned());
    let mut nets = vec!["d2", "d3", "te"];
    if ohm.is_some() {
        nets.extend(["cs_p", "sclk_p", "mosi_p"]);
    }
    let netlist = s3_spi_netlist(&nets, "cs", "mosi", "sclk", "miso", &parts);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(STOP));
    let status = session.status();
    let results = super::session::finish(session);
    (status, results.diagnostics().to_vec())
}

#[test]
fn s3_spi2_through_series_resistors_reaches_st77916_as_a_direct_line_does() {
    let direct = s3_spi2_into_st77916_through(None);
    assert_eq!(direct.0, Status::Stopped);
    assert_eq!(s3_spi2_into_st77916_through(Some(33.0)), direct);
}

#[test]
fn s3_spi2_into_an_st77916_behind_a_pull_down_on_sclk_warns_and_takes_nothing() {
    // 3.3 V through the 17 ohm stage and 33 ohm into 10 ohm to ground: 3.3 * 10 / 60 = 0.55 V,
    // under the panel's 0.7 * 3.3 = 2.31 V.
    let protocol = |diagnostics: &[Diagnostic]| {
        diagnostics
            .iter()
            .filter(|d| matches!(d, Diagnostic::ChipProtocol { part, .. } if part.to_string() == "#lcd1"))
            .count()
    };
    let (status, taken) = s3_spi2_into_st77916_through(Some(33.0));
    assert_eq!(status, Status::Stopped);
    assert!(
        protocol(&taken) > 0,
        "the panel reads the 0x9F it takes: {taken:?}"
    );
    let (status, diagnostics) =
        s3_spi2_into_st77916_with(Some(33.0), &[resistor("rpd", "sclk_p", "gnd", 10.0)]);
    assert_eq!(status, Status::Stopped, "{diagnostics:?}");
    assert_eq!(protocol(&diagnostics), 0, "{diagnostics:?}");
    let [levels] = link_levels(&diagnostics)[..] else {
        panic!("expected one ChipLinkLevels, got {diagnostics:?}");
    };
    assert_eq!(levels.pin.to_string(), "#u1.pin.GPIO12");
    assert_eq!(levels.other.to_string(), "#lcd1.pin.SCLK");
    assert_eq!(levels.net.to_string(), "#net.sclk_p");
    assert_eq!(levels.kind, LinkKind::Spi);
    assert_eq!(
        (levels.level, levels.limit),
        (LinkLevel::High, LinkLimit::Vih)
    );
    assert!(
        (levels.volts - 3.3 * 10.0 / 60.0).abs() < 1e-6,
        "{}",
        levels.volts
    );
}

/// An ST77916 whose VCC is on ground takes nothing from SPI2: it reads no 0x9F to warn on,
/// nothing warns, and the run ends.
#[test]
fn s3_spi2_into_an_unpowered_st77916_takes_nothing() {
    let panel = r#"{ "name": "lcd1", "kind": "st77916",
          "pins": { "VCC": "gnd", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "mosi", "D1": "miso", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" },
          "output": {STAGE}, "input_threshold": {THRESHOLD} }"#
        .replace("{STAGE}", STAGE)
        .replace("{THRESHOLD}", THRESHOLD);
    let netlist = s3_spi_netlist(&["d2", "d3", "te"], "cs", "mosi", "sclk", "miso", &[panel]);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(STOP));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let diagnostics = super::session::finish(session).diagnostics().to_vec();
    let lcd1: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.refs().iter().any(|r| r.to_string().starts_with("#lcd1")))
        .collect();
    assert_eq!(lcd1, Vec::<&Diagnostic>::new());
    assert_eq!(link_levels(&diagnostics), Vec::<&LinkLevels>::new());
}

#[test]
fn s3_spi2_miso_through_a_series_resistor_faults_on_read() {
    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st77916",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "mosi", "D1": "d1", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" }},
          "output": {STAGE}, "input_threshold": {THRESHOLD} }}"#
    );
    let series = r#"{ "name": "rmiso", "kind": "resistor", "pins": { "a": "miso", "b": "d1" },
        "resistance": { "value": 330.0, "unit": "ohm" }, "ratings": { "power": null } }"#
        .to_string();
    let netlist = s3_spi_netlist(
        &["d1", "d2", "d3", "te"],
        "cs",
        "mosi",
        "sclk",
        "miso",
        &[panel, series],
    );
    let session = run_session(&netlist);
    assert_eq!(session.status(), Status::Faulted);
    let Some(Diagnostic::ChipLinkUnsupported {
        pin,
        other,
        peripheral,
        kind,
        ..
    }) = session.fault()
    else {
        panic!("expected ChipLinkUnsupported, got {:?}", session.fault());
    };
    assert_eq!(pin.to_string(), "#u1.pin.GPIO13");
    assert_eq!(other.to_string(), "#rmiso.pin.a");
    assert_eq!(*peripheral, "SPI2");
    assert_eq!(*kind, LinkKind::Spi);
}

#[test]
fn s3_spi3_routing_faults_name_spi3_and_direct_st77916_succeeds() {
    let loopback = s3_spi_netlist_with(
        jedec_id_spi3_program().elf(),
        &[],
        "cs",
        "mosi",
        "sclk",
        "mosi",
        &[],
    );
    let session = run_session(&loopback);
    assert_eq!(session.status(), Status::Faulted);
    assert!(matches!(
        session.fault(),
        Some(Diagnostic::ChipLinkUnsupported {
            peripheral: "SPI3",
            kind: LinkKind::Spi,
            ..
        })
    ));

    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st77916",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "mosi", "D1": "miso", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" }},
          "output": {STAGE}, "input_threshold": {THRESHOLD} }}"#
    );
    let pull = r#"{ "name": "rcs", "kind": "resistor", "pins": { "a": "cs", "b": "vdd" },
        "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } }"#
        .to_string();
    let direct = s3_spi_netlist_with(
        jedec_id_spi3_program().elf(),
        &["d2", "d3", "te"],
        "cs",
        "mosi",
        "sclk",
        "miso",
        &[panel, pull],
    );
    let session = run_session(&direct);
    assert_eq!(session.status(), Status::Stopped);
    assert_eq!(session.fault(), None);
}

/// SPI2 into a panel straight on its pins, with `extra` parts, stopped at `stop`.
fn s3_spi2_into_st77916_until(stop: u64, extra: &[String]) -> Session {
    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st77916",
          "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "mosi", "D1": "miso", "D2": "d2", "D3": "d3",
                    "RST": "vdd", "TE": "te", "BLK": "gnd" }},
          "output": {STAGE}, "input_threshold": {THRESHOLD} }}"#
    );
    let mut parts = vec![panel];
    parts.extend(extra.iter().cloned());
    let netlist = s3_spi_netlist_until(
        stop,
        jedec_id_program().elf(),
        &["d2", "d3", "te"],
        ["cs", "mosi", "sclk", "miso"],
        &parts,
    );
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    session
}

/// An SPI2 transfer the stop cuts on an SCLK line with a capacitor ends the run with
/// `chip.link_unsupported` at the stop, as the whole transfer ending before the stop does. The
/// same cut with nothing on SCLK runs clean.
#[test]
fn an_s3_spi_transfer_cut_at_the_stop_on_a_line_with_a_capacitor_faults() {
    let session = s3_spi2_into_st77916_until(20 * US, &[]);
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let folder = crate::run_folder::render(
        b"{}",
        None,
        &super::session::finish(session),
        crate::timestamp::Timestamp::from_unix_seconds(0),
    );
    let link = String::from_utf8(folder.file("traces/link.csv").unwrap().to_vec()).unwrap();
    let row: Vec<&str> = link.lines().nth(1).expect("SPI2 sent").split(',').collect();
    let (end, start): (u64, u64) = (row[0].parse().unwrap(), row[1].parse().unwrap());
    assert!(start < end, "{link}");
    let mid = start + (end - start) / 2;

    let cut = s3_spi2_into_st77916_until(mid, &[]);
    assert_eq!(cut.status(), Status::Stopped, "{:?}", cut.fault());

    let cut = s3_spi2_into_st77916_until(mid, &[capacitor("c1", "sclk", 1e-9)]);
    assert_eq!(cut.status(), Status::Faulted);
    assert!(
        matches!(
            cut.fault(),
            Some(Diagnostic::ChipLinkUnsupported {
                other,
                at,
                peripheral: "SPI2",
                kind: LinkKind::Spi,
                ..
            }) if other.to_string() == "#c1.pin.a" && *at == Time::from_ps(mid)
        ),
        "{:?}",
        cut.fault()
    );
    let whole = s3_spi2_into_st77916_until(20 * US, &[capacitor("c1", "sclk", 1e-9)]);
    assert!(
        matches!(
            whole.fault(),
            Some(Diagnostic::ChipLinkUnsupported { other, at, .. })
                if other.to_string() == "#c1.pin.a" && *at == Time::from_ps(end)
        ),
        "{:?}",
        whole.fault()
    );
}

/// A 1 MHz replay of one write from 5 us to 437 us, with `extra` parts, stopped at `stop`.
fn spi_replay_until(stop: u64, extra: &[String]) -> Session {
    let bytes: Vec<u8> = (0..54).collect();
    let mut parts = vec![format!(
        r#"{{ "name": "rp1", "kind": "spi_replay",
          "pins": {{ "VCC": "vcc", "GND": "gnd", "CS": "cs", "SCLK": "sclk",
                    "D0": "d0", "D1": "d1", "D2": "d2", "D3": "d3" }},
          "clock_hz": {{ "value": 1000000, "unit": "Hz" }},
          "output": {STAGE},
          "events": [{{ "t_ps": {start}, "phases": [], "lanes": 1, "bytes": {bytes:?},
                        "cs": "released" }}] }}"#,
        start = 5 * US,
    )];
    for net in ["cs", "sclk", "d0", "d1", "d2", "d3"] {
        parts.push(resistor(&format!("r{net}"), net, "gnd", 1e6));
    }
    parts.extend(extra.iter().cloned());
    let netlist = circuit(stop, &["cs", "sclk", "d0", "d1", "d2", "d3"], &parts);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    session
}

/// A replayed SPI record the stop cuts on a line with a capacitor faults at the stop, as the
/// record ending before the stop does.
#[test]
fn a_replayed_spi_record_cut_at_the_stop_on_a_line_with_a_capacitor_faults() {
    let cap = [capacitor("c1", "sclk", 1e-9)];
    let whole = spi_replay_until(500 * US, &cap);
    assert!(
        matches!(
            whole.fault(),
            Some(Diagnostic::ChipLinkUnsupported { at, kind: LinkKind::Spi, .. })
                if *at == Time::from_ps(437 * US)
        ),
        "{:?}",
        whole.fault()
    );
    let cut = spi_replay_until(200 * US, &[]);
    assert_eq!(cut.status(), Status::Stopped, "{:?}", cut.fault());
    let cut = spi_replay_until(200 * US, &cap);
    assert_eq!(cut.status(), Status::Faulted);
    assert!(
        matches!(
            cut.fault(),
            Some(Diagnostic::ChipLinkUnsupported { other, at, kind: LinkKind::Spi, .. })
                if other.to_string() == "#c1.pin.a" && *at == Time::from_ps(200 * US)
        ),
        "{:?}",
        cut.fault()
    );
}

/// An SG90 on `vservo` volts, rated down to 3 V, under 0.5 V pulses from a replay on a 0.5 V
/// rail: the codes and refs of the run's warnings.
fn servo_under_half_volt_pulses(vservo: f64) -> Vec<(String, String)> {
    servo_pulses(
        vservo,
        r#", "ratings": { "supply_min": { "value": 3.0, "unit": "V" } }"#,
    )
    .0
}

/// [`servo_under_half_volt_pulses`] with `ratings` after the servo's `input_threshold`, and the
/// shaft's angle at the end, in degrees.
fn servo_pulses(vservo: f64, ratings: &str) -> (Vec<(String, String)>, f64) {
    let source = |name: &str, net: &str, volts: f64| {
        format!(
            r#"{{ "name": "{name}", "kind": "voltage_source", "pins": {{ "p": "{net}", "n": "gnd" }},
              "voltage": {{ "value": {volts:?}, "unit": "V" }} }}"#
        )
    };
    let parts = [
        source("vsig", "vsig", 0.5),
        source("vservo", "vservo", vservo),
        format!(
            r#"{{ "name": "rp1", "kind": "pulses_replay",
              "pins": {{ "VCC": "vsig", "GND": "gnd", "OUT": "sig" }},
              "idle": false, "output": {STAGE},
              "events": [{{ "t_ps": {at}, "pulses": [{{ "level": true, "ps": 1500000000 }},
                                                    {{ "level": false, "ps": 1000000 }}] }}] }}"#,
            at = 5 * US,
        ),
        r#"{ "name": "servo", "kind": "sg90",
          "pins": { "VCC": "vservo", "GND": "gnd", "SIGNAL": "sig" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                               "high": { "value": 0.5, "unit": "1" } }RATINGS }"#
            .replace("RATINGS", ratings),
    ];
    let stop = 2_000 * US;
    let netlist = circuit(stop, &["vsig", "vservo", "sig"], &parts);
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(stop));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    let mut found: Vec<(String, String)> = session
        .diagnostics()
        .iter()
        .map(|d| {
            let refs: Vec<String> = d.refs().iter().map(|r| r.to_string()).collect();
            (d.code().to_string(), refs.join(" "))
        })
        .collect();
    found.dedup();
    let angle = session
        .angle(&Name::new("servo").unwrap())
        .expect("a servo shows an angle");
    (found, angle)
}

/// A servo under the 3 V its part rates reads nothing, so 0.5 V pulses warn only its supply.
/// At 5 V the same pulses sit under its VIH and warn `chip.link_levels`.
#[test]
fn an_under_supplied_servo_takes_nothing_and_warns_only_its_supply() {
    assert_eq!(
        servo_under_half_volt_pulses(2.0),
        [(
            "rating.supply_low".to_string(),
            "#servo.pin.VCC".to_string()
        )]
    );
    let powered = servo_under_half_volt_pulses(5.0);
    assert_eq!(
        powered
            .iter()
            .map(|(code, _)| code.as_str())
            .collect::<Vec<_>>(),
        ["chip.link_levels"],
        "{powered:?}"
    );
}

/// `chain` on `vpx`, which holds `volts` and steps to each `(t_ps, volts)` of `steps`.
fn pixel_supply(volts: f64, steps: &[(u64, f64)]) -> String {
    let events: Vec<String> = steps
        .iter()
        .map(|(t, v)| format!(r#"{{ "t_ps": {t}, "level": {{ "value": {v:?}, "unit": "V" }} }}"#))
        .collect();
    format!(
        r#"{{ "name": "vpx", "kind": "voltage_source", "pins": {{ "p": "vpx", "n": "gnd" }},
          "voltage": {{ "kind": "steps", "initial": {{ "value": {volts:?}, "unit": "V" }},
            "events": [{}] }} }}"#,
        events.join(", ")
    )
}

/// One WS2812 on `vpx` reading `din`, powered from 3.0 V and released under 0.9 of that.
fn ws2812_from_3v(din: &str) -> String {
    format!(
        r#"{{ "name": "px1", "kind": "ws2812",
          "pins": {{ "VCC": "vpx", "GND": "gnd", "DIN": "{din}" }},
          "leds": 1, "input_threshold": {THRESHOLD},
          "min_supply": {{ "value": 3.0, "unit": "V" }} }}"#
    )
}

/// What a pixel powered from 3.0 V latches from a frame at 60 us whose high is its own
/// supply, which starts at `volts` and steps to each of `steps`: as a record from a replay on
/// that supply, and as a source stepping the same frame in full physics.
fn latched_on(volts: f64, steps: &[(u64, f64)], frame: f64) -> (Latched, Latched) {
    let train = colour_train([0x34, 0x12, 0x56]);
    let start = 60 * US;
    let replay =
        colour_replays("din", &train, &[start]).replace(r#""VCC": "vcc""#, r#""VCC": "vpx""#);
    let records = circuit(
        LATCH_STOP,
        &["vpx", "din"],
        &[pixel_supply(volts, steps), replay, ws2812_from_3v("din")],
    );
    let [source, stage] = colour_source_from(&train, start, frame);
    let physics = circuit(
        LATCH_STOP,
        &["vpx", "src", "din"],
        &[
            pixel_supply(volts, steps),
            source,
            stage.replace("\"out\"", "\"din\""),
            ws2812_from_3v("din"),
        ],
    );
    (latched(&records), latched(&physics))
}

/// A pixel powers up at its 3.0 V minimum and powers down only under 0.9 of it, 2.7 V. One
/// that powered up at 3.3 V and sagged to 2.85 V still takes a 2.85 V frame, as a record and
/// as the same edges in full physics alike. One that starts at 2.85 V never powered up, so it
/// takes nothing either way.
#[test]
fn a_pixel_that_sagged_inside_its_release_band_takes_a_record_as_full_physics_does() {
    let (records, physics) = latched_on(3.3, &[(50 * US, 2.85)], 2.85);
    assert_eq!(records.0, vec![[0x34, 0x12, 0x56]]);
    assert!(records.1.is_some());
    assert_eq!(records, physics);
    let (records, physics) = latched_on(2.85, &[], 2.85);
    assert_eq!(records, (vec![[0, 0, 0]], None));
    assert_eq!(records, physics);
}

/// The servo's model follows no pulse under its own 3.0 V floor, rating or none. So a servo
/// with no rated minimum at 2.0 V takes nothing either, and its 0.5 V pulses warn nothing,
/// where they would sit under its VIH were it powered. A source stepping the same pulse in
/// full physics leaves the shaft where it was too.
#[test]
fn an_unrated_servo_under_its_own_floor_takes_nothing_and_warns_nothing() {
    let (found, angle) = servo_pulses(2.0, "");
    assert_eq!(found, []);
    let physics = circuit(
        2_000 * US,
        &["vservo", "sig"],
        &[
            r#"{ "name": "vservo", "kind": "voltage_source", "pins": { "p": "vservo", "n": "gnd" },
              "voltage": { "value": 2.0, "unit": "V" } }"#
                .to_string(),
            format!(
                r#"{{ "name": "vsig", "kind": "voltage_source", "pins": {{ "p": "sig", "n": "gnd" }},
                  "voltage": {{ "kind": "steps", "initial": {{ "value": 0.0, "unit": "V" }},
                    "events": [{{ "t_ps": {}, "level": {{ "value": 0.5, "unit": "V" }} }},
                               {{ "t_ps": {}, "level": {{ "value": 0.0, "unit": "V" }} }}] }} }}"#,
                5 * US,
                5 * US + 1_500_000_000,
            ),
            r#"{ "name": "servo", "kind": "sg90",
              "pins": { "VCC": "vservo", "GND": "gnd", "SIGNAL": "sig" },
              "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                                   "high": { "value": 0.5, "unit": "1" } } }"#
                .to_string(),
        ],
    );
    let mut session = open(&physics, Vec::new(), BUDGET);
    session.advance_to(Time::from_ps(2_000 * US));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    assert_eq!(session.diagnostics(), []);
    assert_eq!(session.angle(&Name::new("servo").unwrap()), Some(angle));
}
