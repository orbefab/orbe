//! Unit and circuit tests for the `hc_sr04` ultrasonic distance sensor.

use orbe_model::{Cx, Device, Draw, Drive, Fields, Inputs, Levels, Time};

use super::model::{
    BURST_PS, HcSr04, MAX_RANGE_M, MIN_RANGE_M, MIN_SUPPLY_V, QUIESCENT_CURRENT_A, TIMEOUT_PS,
    TRIGGER_MIN_PS, WORKING_CURRENT_A, echo_width_ps,
};
use crate::blob::Blobs;
use crate::diagnostic::{Diagnostic, ProtocolRule, ValueRule};
use crate::finite::Finite;
use crate::name::{Name, Ref};
use crate::netlist::{self, Analysis, Appended, Chip, Model};
use crate::run_folder::{self, Results};
use crate::session::{Input, Session, Setting, Status};
use crate::timestamp::Timestamp;
use crate::tran::{self, Rows};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

fn cx_with_distance(distance_m: f64) -> Cx {
    Cx::default().with_inputs(Inputs::NONE.with(0, distance_m))
}

fn powered_dev() -> HcSr04 {
    let mut dev = HcSr04::new(&Fields::NONE).unwrap();
    dev.supply_powered(Levels::from_slice(&[false]));
    dev
}

fn pulse_trig(dev: &mut HcSr04, cx: &mut Cx, start_ps: u64, width_ps: u64) -> Time {
    let rise = Time::from_ps(start_ps);
    let fall = Time::from_ps(start_ps + width_ps);
    dev.input(cx, rise, Levels::from_slice(&[true]));
    dev.input(cx, fall, Levels::from_slice(&[false]));
    fall
}

fn voltage(session: &Session, net_name: &str) -> f64 {
    let r: Ref = format!("#net.{net_name}").parse().unwrap();
    session.probe().unwrap().get(&r).unwrap().get()
}

fn set_distance(at_ps: u64, distance_m: f64) -> Input {
    Input {
        part: Name::new("us").unwrap(),
        at: Time::from_ps(at_ps),
        setting: Setting::Level {
            field: "distance".to_string(),
            value: Finite::new(distance_m).unwrap(),
        },
    }
}

#[test]
fn echo_width_matches_speed_of_sound_blanking_and_timeout() {
    // 50 cm: 2 * 0.50 / 343.0 = 2915.451895 us
    assert_eq!(echo_width_ps(0.50), 2_915_451_895);
    // 1.00 m: 2 * 1.00 / 343.0 = 5830.903790 us
    assert_eq!(echo_width_ps(1.00), 5_830_903_790);
    // 2.00 m: 2 * 2.00 / 343.0 = 11661.807580 us
    assert_eq!(echo_width_ps(2.00), 11_661_807_580);
    // Exact range boundaries
    assert_eq!(echo_width_ps(MIN_RANGE_M), 116_618_076);
    assert_eq!(echo_width_ps(MAX_RANGE_M), 23_323_615_160);
    // Blanking floor: below 2 cm clamps to 2 cm
    assert_eq!(echo_width_ps(0.0), echo_width_ps(MIN_RANGE_M));
    assert_eq!(echo_width_ps(0.01), echo_width_ps(MIN_RANGE_M));
    // Out of range: > 4 m gives 38 ms timeout
    assert_eq!(echo_width_ps(4.01), TIMEOUT_PS);
    assert_eq!(echo_width_ps(10.0), TIMEOUT_PS);
}

#[test]
fn valid_trigger_measures_multiple_distances_and_out_of_range() {
    let mut dev = powered_dev();
    assert_eq!(dev.drive().get(0), Drive::Low);
    assert_eq!(
        dev.draw(),
        Draw {
            amps: QUIESCENT_CURRENT_A,
            holds_above_v: MIN_SUPPLY_V,
        }
    );

    let mut now = MS;
    for &(distance_m, expected_width_ps) in &[
        (0.01, echo_width_ps(MIN_RANGE_M)),
        (0.25, echo_width_ps(0.25)),
        (0.50, echo_width_ps(0.50)),
        (2.50, echo_width_ps(2.50)),
        (4.00, echo_width_ps(4.00)),
        (5.00, TIMEOUT_PS),
    ] {
        let mut cx = cx_with_distance(distance_m);
        let fall = pulse_trig(&mut dev, &mut cx, now, TRIGGER_MIN_PS);
        assert_eq!(cx.broken(), None);
        // During burst: ECHO still low, working current 15 mA
        assert_eq!(dev.drive().get(0), Drive::Low);
        assert_eq!(dev.draw().amps, WORKING_CURRENT_A);

        let burst_end = Time::from_ps(fall.as_ps() + BURST_PS);
        assert_eq!(
            dev.run_until(&mut cx, Time::from_ps(burst_end.as_ps() - 1)),
            None
        );
        let stop_rise = dev
            .run_until(&mut cx, Time::from_ps(burst_end.as_ps() + 50 * MS))
            .expect("ECHO rises after burst");
        assert_eq!(stop_rise.at, burst_end);
        assert_eq!(dev.drive().get(0), Drive::High);
        assert_eq!(dev.draw().amps, WORKING_CURRENT_A);

        let echo_end = Time::from_ps(burst_end.as_ps() + expected_width_ps);
        assert_eq!(
            dev.run_until(&mut cx, Time::from_ps(echo_end.as_ps() - 1)),
            None
        );
        let stop_fall = dev
            .run_until(&mut cx, Time::from_ps(echo_end.as_ps() + 10 * MS))
            .expect("ECHO falls after round-trip time");
        assert_eq!(stop_fall.at, echo_end);
        assert_eq!(dev.drive().get(0), Drive::Low);
        assert_eq!(dev.draw().amps, QUIESCENT_CURRENT_A);

        now = echo_end.as_ps() + MS;
    }
}

#[test]
fn too_short_trigger_warns_and_leaves_echo_low() {
    let mut dev = powered_dev();
    let mut cx = cx_with_distance(0.50);
    let fall = pulse_trig(&mut dev, &mut cx, MS, TRIGGER_MIN_PS - 1);
    assert_eq!(cx.broken(), Some(("trigger_width", fall)));
    assert_eq!(dev.drive().get(0), Drive::Low);
    assert_eq!(dev.draw().amps, QUIESCENT_CURRENT_A);
    assert_eq!(dev.run_until(&mut cx, Time::from_ps(100 * MS)), None);
    assert_eq!(dev.drive().get(0), Drive::Low);
}

#[test]
fn trigger_while_busy_is_ignored_and_mid_echo_distance_change_waits_for_next_ping() {
    let mut dev = powered_dev();
    let mut cx = cx_with_distance(1.0);
    let fall = pulse_trig(&mut dev, &mut cx, MS, 15 * US);
    let burst_end = Time::from_ps(fall.as_ps() + BURST_PS);
    // Retrigger during burst is ignored
    let _ = pulse_trig(&mut dev, &mut cx, fall.as_ps() + 50 * US, 15 * US);
    assert_eq!(cx.broken(), None);

    let stop_rise = dev
        .run_until(&mut cx, Time::from_ps(burst_end.as_ps() + 50 * MS))
        .unwrap();
    assert_eq!(stop_rise.at, burst_end);
    assert_eq!(dev.drive().get(0), Drive::High);

    // Distance changes mid-echo; current echo still ends at the 1.0 m width
    let mut cx2 = cx_with_distance(0.20);
    let _ = pulse_trig(&mut dev, &mut cx2, burst_end.as_ps() + MS, 15 * US);
    let expected_end = Time::from_ps(burst_end.as_ps() + echo_width_ps(1.0));
    let stop_fall = dev
        .run_until(&mut cx2, Time::from_ps(expected_end.as_ps() + 50 * MS))
        .unwrap();
    assert_eq!(stop_fall.at, expected_end);
    assert_eq!(dev.drive().get(0), Drive::Low);
}

#[test]
fn unpowered_and_trig_high_at_power_on_stay_silent() {
    let mut dev = HcSr04::new(&Fields::NONE).unwrap();
    assert_eq!(dev.drive().get(0), Drive::Off);
    assert_eq!(dev.draw(), Draw::NONE);

    // Trigger while unpowered does nothing and warns nothing
    let mut cx = cx_with_distance(0.50);
    let _ = pulse_trig(&mut dev, &mut cx, MS, 5 * US);
    assert_eq!(cx.broken(), None);
    let _ = pulse_trig(&mut dev, &mut cx, 2 * MS, 15 * US);
    assert_eq!(cx.broken(), None);
    assert_eq!(dev.run_until(&mut cx, Time::from_ps(50 * MS)), None);

    // Power on while TRIG is already high: its falling edge does not trigger or warn
    dev.supply_powered(Levels::from_slice(&[true]));
    dev.input(
        &mut cx,
        Time::from_ps(51 * MS),
        Levels::from_slice(&[false]),
    );
    assert_eq!(cx.broken(), None);
    assert_eq!(dev.run_until(&mut cx, Time::from_ps(100 * MS)), None);
    assert_eq!(dev.drive().get(0), Drive::Low);

    // Supply release mid-echo resets state cleanly
    let fall = pulse_trig(&mut dev, &mut cx, 101 * MS, 15 * US);
    let burst_end = Time::from_ps(fall.as_ps() + BURST_PS);
    let _ = dev.run_until(&mut cx, burst_end);
    assert_eq!(dev.drive().get(0), Drive::High);
    dev.supply_released();
    assert_eq!(dev.drive().get(0), Drive::Off);
    assert_eq!(dev.draw(), Draw::NONE);
    assert_eq!(dev.run_until(&mut cx, Time::from_ps(200 * MS)), None);
}

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

fn hc_sr04_part(distance: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "name": "us",
        "kind": "hc_sr04",
        "pins": { "VCC": "vcc", "TRIG": "trig", "ECHO": "echo", "GND": "gnd" },
        "output": {
            "high_drop": val(0.0, "V"),
            "high_resistance": val(100.0, "ohm"),
            "low_drop": val(0.0, "V"),
            "low_resistance": val(100.0, "ohm"),
        },
        "input_threshold": {
            "low": val(0.8, "V"),
            "high": val(2.0, "V"),
        },
        "distance": distance,
        "ratings": {
            "supply_min": val(4.5, "V"),
            "supply_max": val(5.5, "V"),
        },
    })
}

fn base_netlist(
    stop_ps: u64,
    max_step_ps: u64,
    vcc_wave: serde_json::Value,
    trig_wave: serde_json::Value,
    distance: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": {
            "transient": {
                "stop_ps": stop_ps,
                "max_step_ps": max_step_ps,
                "grid_ps": max_step_ps,
            }
        },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "trig", "echo"],
        "parts": [
            {
                "name": "vcc_src",
                "kind": "voltage_source",
                "pins": { "p": "vcc", "n": "gnd" },
                "voltage": vcc_wave,
            },
            {
                "name": "trig_src",
                "kind": "voltage_source",
                "pins": { "p": "trig", "n": "gnd" },
                "voltage": trig_wave,
            },
            hc_sr04_part(distance),
        ],
    })
}

fn parse_json(doc: &serde_json::Value) -> Result<netlist::Netlist, Vec<Diagnostic>> {
    let bytes = serde_json::to_vec(doc).unwrap();
    netlist::parse_with(&bytes, &Blobs::new())
}

#[test]
fn netlist_parse_accepts_valid_and_rejects_bad_fields() {
    let valid = base_netlist(
        10 * MS,
        100 * US,
        val(5.0, "V"),
        val(0.0, "V"),
        val(1.0, "m"),
    );
    let nl = parse_json(&valid).expect("valid hc_sr04 netlist");
    let id = nl.part_id(&Name::new("us").unwrap()).unwrap();
    assert!(matches!(nl.part(id).model, Model::Chip(Chip::HcSr04(_))));
    assert_eq!(netlist::live_fields("hc_sr04"), &["distance"]);

    // Negative distance is rejected with ValueRule::Range
    let neg = base_netlist(
        10 * MS,
        100 * US,
        val(5.0, "V"),
        val(0.0, "V"),
        val(-0.1, "m"),
    );
    let diags = parse_json(&neg).unwrap_err();
    assert!(diags.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue {
            field,
            rule: ValueRule::Range(_),
            ..
        } if field == "distance"
    )));

    // Wrong unit is rejected with NetlistUnit
    let bad_unit = base_netlist(
        10 * MS,
        100 * US,
        val(5.0, "V"),
        val(0.0, "V"),
        val(1.0, "V"),
    );
    let diags = parse_json(&bad_unit).unwrap_err();
    assert!(
        diags
            .iter()
            .any(|d| matches!(d, Diagnostic::NetlistUnit { field, .. } if field == "distance"))
    );
}

#[test]
fn circuit_unpowered_at_zero_stays_silent() {
    let doc = base_netlist(
        5 * MS,
        100 * US,
        val(0.0, "V"),
        serde_json::json!({
            "kind": "pulse",
            "initial": val(0.0, "V"),
            "pulsed": val(5.0, "V"),
            "delay_ps": MS,
            "width_ps": 15 * US,
            "period_ps": 10 * MS,
        }),
        val(0.5, "m"),
    );
    let nl = parse_json(&doc).unwrap();
    let mut session = Session::open(nl).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(5 * MS)), Status::Stopped);
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
    let echo = voltage(&session, "echo");
    assert!(echo.abs() < 1e-6, "unpowered ECHO stays at 0 V, got {echo}");
}

#[test]
fn circuit_power_ramp_up_and_down_stay_silent_at_fine_and_coarse_steps() {
    for max_step_ps in [20 * US, 500 * US] {
        // Ramp VCC from 0 V -> 5 V -> 0 V via RC filter (10 ohm * 100 uF = 1 ms)
        let doc = serde_json::json!({
            "version": 1,
            "seed": 0,
            "analysis": {
                "transient": {
                    "stop_ps": 20 * MS,
                    "max_step_ps": max_step_ps,
                    "grid_ps": max_step_ps,
                }
            },
            "ground": "gnd",
            "nets": ["gnd", "vin", "vcc", "trig", "echo"],
            "parts": [
                {
                    "name": "vin_src",
                    "kind": "voltage_source",
                    "pins": { "p": "vin", "n": "gnd" },
                    "voltage": {
                        "kind": "steps",
                        "initial": val(0.0, "V"),
                        "events": [
                            { "t_ps": MS, "level": val(5.0, "V") },
                            { "t_ps": 10 * MS, "level": val(0.0, "V") },
                        ],
                    },
                },
                {
                    "name": "r_rail",
                    "kind": "resistor",
                    "pins": { "a": "vin", "b": "vcc" },
                    "resistance": val(10.0, "ohm"),
                    "ratings": { "power": null },
                },
                {
                    "name": "c_rail",
                    "kind": "capacitor",
                    "pins": { "a": "vcc", "b": "gnd" },
                    "capacitance": val(100e-6, "F"),
                    "initial": val(0.0, "V"),
                },
                {
                    "name": "trig_src",
                    "kind": "voltage_source",
                    "pins": { "p": "trig", "n": "gnd" },
                    "voltage": val(0.0, "V"),
                },
                hc_sr04_part(val(0.5, "m")),
            ],
        });
        let nl = parse_json(&doc).unwrap();
        let mut session = Session::open(nl).unwrap();
        assert_eq!(session.advance_to(Time::from_ps(20 * MS)), Status::Stopped);
        assert!(
            session.diagnostics().is_empty(),
            "step {max_step_ps}: {:?}",
            session.diagnostics()
        );
    }
}

#[test]
fn circuit_supply_sag_warns_drops_echo_and_recovers() {
    // Power at 5 V, trigger at 1 ms, sag to 3.5 V mid-echo at 2 ms, recover to 5 V at 5 ms,
    // trigger again at 7 ms and check ECHO rises and falls cleanly.
    let doc = base_netlist(
        15 * MS,
        100 * US,
        serde_json::json!({
            "kind": "steps",
            "initial": val(5.0, "V"),
            "events": [
                { "t_ps": 2 * MS, "level": val(3.5, "V") },
                { "t_ps": 5 * MS, "level": val(5.0, "V") },
            ],
        }),
        serde_json::json!({
            "kind": "steps",
            "initial": val(0.0, "V"),
            "events": [
                { "t_ps": MS, "level": val(5.0, "V") },
                { "t_ps": MS + 15 * US, "level": val(0.0, "V") },
                { "t_ps": 7 * MS, "level": val(5.0, "V") },
                { "t_ps": 7 * MS + 15 * US, "level": val(0.0, "V") },
            ],
        }),
        val(0.5, "m"),
    );
    let nl = parse_json(&doc).unwrap();
    let mut session = Session::open(nl).unwrap();

    // First echo is high at 1.5 ms (burst ended at 1.215 ms)
    assert_eq!(
        session.advance_to(Time::from_ps(1_500 * US)),
        Status::Running
    );
    assert!(voltage(&session, "echo") > 4.5);

    // Mid-sag at 3 ms: released, ECHO drops to ~0 V, supply_low warning recorded
    assert_eq!(session.advance_to(Time::from_ps(3 * MS)), Status::Running);
    assert!(voltage(&session, "echo") < 0.5);

    // After recovery and second trigger at 7 ms -> burst ends 7.215 ms, echo high until ~10.130 ms
    assert_eq!(session.advance_to(Time::from_ps(8 * MS)), Status::Running);
    assert!(voltage(&session, "echo") > 4.5);
    assert_eq!(session.advance_to(Time::from_ps(12 * MS)), Status::Running);
    assert!(voltage(&session, "echo") < 0.5);

    assert!(
        session
            .diagnostics()
            .iter()
            .any(|d| matches!(d, Diagnostic::RatingSupplyLow { .. })),
        "expected RatingSupplyLow, got {:?}",
        session.diagnostics()
    );
}

#[test]
fn circuit_too_short_trigger_reports_protocol_warning() {
    let doc = base_netlist(
        5 * MS,
        100 * US,
        val(5.0, "V"),
        serde_json::json!({
            "kind": "pulse",
            "initial": val(0.0, "V"),
            "pulsed": val(5.0, "V"),
            "delay_ps": MS,
            "width_ps": 5 * US,
            "period_ps": 10 * MS,
        }),
        val(0.5, "m"),
    );
    let nl = parse_json(&doc).unwrap();
    let mut session = Session::open(nl).unwrap();
    assert_eq!(session.advance_to(Time::from_ps(5 * MS)), Status::Stopped);
    assert!(
        session.diagnostics().iter().any(|d| matches!(
            d,
            Diagnostic::ChipProtocol {
                rule: ProtocolRule::TriggerWidth,
                ..
            }
        )),
        "expected TriggerWidth, got {:?}",
        session.diagnostics()
    );
}

#[test]
fn circuit_batch_matches_chunked_and_rewind_with_live_distance_set() {
    // Two triggers: 1 ms (distance 0.5 m) and 10 ms (distance changed to 1.0 m at 6 ms).
    let trig = serde_json::json!({
        "kind": "steps",
        "initial": val(0.0, "V"),
        "events": [
            { "t_ps": MS, "level": val(5.0, "V") },
            { "t_ps": MS + 15 * US, "level": val(0.0, "V") },
            { "t_ps": 10 * MS, "level": val(5.0, "V") },
            { "t_ps": 10 * MS + 15 * US, "level": val(0.0, "V") },
        ],
    });
    let distance_steps = serde_json::json!({
        "kind": "steps",
        "initial": val(0.5, "m"),
        "events": [
            { "t_ps": 6 * MS, "level": val(1.0, "m") },
        ],
    });
    let stop_ps = 20 * MS;

    // Open a recorded session with initial distance 0.5 m, advance past a live change to force
    // a rewind of the ahead step, and compare the full run folder against a single batch run.
    let base = parse_json(&base_netlist(
        stop_ps,
        500 * US,
        val(5.0, "V"),
        trig.clone(),
        val(0.5, "m"),
    ))
    .unwrap();
    let Analysis::Transient(transient) = *base.analysis() else {
        unreachable!();
    };
    let mut live = tran::record(base.clone(), &transient, Rows::Grid).unwrap();
    let mut batch = base;
    let us_id = batch.part_id(&Name::new("us").unwrap()).unwrap();

    // Advance to 5.8 ms (with 500 us max_step, the ahead step already runs past 6 ms), then
    // apply `distance = 1.0 m` at 6 ms so the session rewinds and lands the change cleanly.
    assert_eq!(live.advance_to(Time::from_ps(5_800 * US)), Status::Running);
    let applied = live.apply(&set_distance(6 * MS, 1.0)).unwrap();
    assert_eq!(applied.at, Time::from_ps(6 * MS));
    batch.append(
        us_id,
        applied.at,
        Appended::Level {
            field: "distance".to_string(),
            value: Finite::new(1.0).unwrap(),
        },
    );
    for t in [7 * MS, 10 * MS, 13 * MS, 15 * MS, 17 * MS] {
        assert_eq!(live.advance_to(Time::from_ps(t)), Status::Running);
    }
    assert_eq!(live.advance_to(Time::from_ps(stop_ps)), Status::Stopped);

    let mut live_diags = Vec::new();
    let live_outcome = live.outcome(&mut live_diags);
    assert!(live_diags.is_empty(), "{live_diags:?}");
    let live_res = Results::new(live_outcome.observations, live_outcome.trace, live_diags);
    let batch_res = crate::simulate(&batch);
    assert!(
        batch_res.diagnostics().is_empty(),
        "{:?}",
        batch_res.diagnostics()
    );

    let batch_folder = run_folder::render(
        &[],
        Some(&batch),
        &batch_res,
        Timestamp::from_unix_seconds(0),
    );
    let live_folder = run_folder::render(
        &[],
        Some(&batch),
        &live_res,
        Timestamp::from_unix_seconds(0),
    );
    for ((name, got), (_, want)) in live_folder.files().zip(batch_folder.files()) {
        assert!(got == want, "{name} differs between live rewind and batch");
    }

    // Verify second echo pulse timing: 1.0 m echo rises at 10.215 ms, lasts 5.8309 ms -> ends ~16.046 ms
    let nl_check = parse_json(&base_netlist(
        stop_ps,
        100 * US,
        val(5.0, "V"),
        trig,
        distance_steps,
    ))
    .unwrap();
    let mut check = Session::open(nl_check).unwrap();
    assert_eq!(check.advance_to(Time::from_ps(15 * MS)), Status::Running);
    assert!(voltage(&check, "echo") > 4.5);
    assert_eq!(check.advance_to(Time::from_ps(17 * MS)), Status::Running);
    assert!(voltage(&check, "echo") < 0.5);
}
