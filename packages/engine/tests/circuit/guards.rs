//! Guards for the supply-ripple floor and the clean-wire fast path, asserted on user-observable
//! waveforms, logic edges, and diagnostics.

use crate::common::{column, trace};
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::logic::Level;
use orbe_engine::netlist;
use orbe_engine::semiconductor::Junction;
use orbe_engine::{Session, Status};
use orbe_model::Time;

fn atmega_blink_doc() -> serde_json::Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/circuits/atmega-blink/netlist.json"
    );
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn intel_hex(words: &[u16]) -> String {
    let mut bytes = Vec::with_capacity(words.len() * 2);
    for &word in words {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    let mut out = String::new();
    for (chunk_idx, chunk) in bytes.chunks(16).enumerate() {
        let addr = (chunk_idx * 16) as u16;
        let len = chunk.len() as u8;
        let mut sum = len.wrapping_add((addr >> 8) as u8).wrapping_add(addr as u8);
        out.push_str(&format!(":{len:02X}{addr:04X}00"));
        for &b in chunk {
            sum = sum.wrapping_add(b);
            out.push_str(&format!("{b:02X}"));
        }
        let csum = (!sum).wrapping_add(1);
        out.push_str(&format!("{csum:02X}\n"));
    }
    out.push_str(":00000001FF\n");
    out
}

/// A 10 uF capacitor charging from 0 V to 5 V through 100 ohm (tau = 1 ms) takes no shortcut,
/// both on a plain RC node and on a supply rail that powers an op-amp.
#[test]
fn large_capacitor_charging_through_resistor_keeps_closed_form() {
    let stop_ps = 5_000_000_000u64;
    let grid_ps = 50_000_000u64;
    let tau_s = 100.0 * 1e-5;

    let plain = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop_ps}, "max_step_ps": 100000000, "grid_ps": {grid_ps} }} }},
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vin", "n": "gnd" }},
               "voltage": {{ "kind": "step", "initial": {{ "value": 0.0, "unit": "V" }}, "at_ps": 1000, "final": {{ "value": 5.0, "unit": "V" }} }} }},
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "vin", "b": "vout" }},
               "resistance": {{ "value": 100.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "vout", "b": "gnd" }},
               "capacitance": {{ "value": 1e-5, "unit": "F" }}, "initial": null }}
          ]
        }}"#
    );

    // Same RC, except `vout` is a supply rail feeding an op-amp's `vcc` (which draws no static
    // supply current), so `c1` qualifies statically as a supply decoupling capacitor and must be
    // held on the 1 nV floor by the dynamic voltage, move, and charging-current guards.
    let supply_rail = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop_ps}, "max_step_ps": 100000000, "grid_ps": {grid_ps} }} }},
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout", "op_out"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vin", "n": "gnd" }},
               "voltage": {{ "kind": "step", "initial": {{ "value": 0.0, "unit": "V" }}, "at_ps": 1000, "final": {{ "value": 5.0, "unit": "V" }} }} }},
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "vin", "b": "vout" }},
               "resistance": {{ "value": 100.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "vout", "b": "gnd" }},
               "capacitance": {{ "value": 1e-5, "unit": "F" }}, "initial": null }},
            {{ "name": "u1", "kind": "op_amp", "pins": {{ "in_p": "gnd", "in_n": "op_out", "out": "op_out", "vcc": "vout", "gnd": "gnd" }},
               "input_headroom": {{ "value": 0.0, "unit": "V" }},
               "open_loop_gain": {{ "value": 100000.0, "unit": "1" }},
               "gain_bandwidth": {{ "value": 1000000.0, "unit": "Hz" }},
               "slew_rate": {{ "value": 1000000.0, "unit": "V/s" }},
               "input_bias_current": {{ "value": 1e-12, "unit": "A" }},
               "swing_high": {{ "value": 0.01, "unit": "V" }},
               "swing_low": {{ "value": 0.01, "unit": "V" }},
               "output_resistance": {{ "value": 100.0, "unit": "ohm" }},
               "short_circuit_current": {{ "value": 0.02, "unit": "A" }},
               "supply_current": {{ "value": 1e-9, "unit": "A" }} }}
          ]
        }}"#
    );

    let slow_supply_rail = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "transient": { "stop_ps": 50000000000, "max_step_ps": 1000000000, "grid_ps": 500000000 } },
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout", "op_out"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" },
               "voltage": { "kind": "step", "initial": { "value": 0.0, "unit": "V" }, "at_ps": 1000, "final": { "value": 5.0, "unit": "V" } } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vin", "b": "vout" },
               "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "c1", "kind": "capacitor", "pins": { "a": "vout", "b": "gnd" },
               "capacitance": { "value": 1e-5, "unit": "F" }, "initial": null },
            { "name": "u1", "kind": "op_amp", "pins": { "in_p": "gnd", "in_n": "op_out", "out": "op_out", "vcc": "vout", "gnd": "gnd" },
               "input_headroom": { "value": 0.0, "unit": "V" },
               "open_loop_gain": { "value": 100000.0, "unit": "1" },
               "gain_bandwidth": { "value": 1000000.0, "unit": "Hz" },
               "slew_rate": { "value": 1000000.0, "unit": "V/s" },
               "input_bias_current": { "value": 1e-12, "unit": "A" },
               "swing_high": { "value": 0.01, "unit": "V" },
               "swing_low": { "value": 0.01, "unit": "V" },
               "output_resistance": { "value": 100.0, "unit": "ohm" },
               "short_circuit_current": { "value": 0.02, "unit": "A" },
               "supply_current": { "value": 1e-9, "unit": "A" } }
          ]
        }"#
    .to_string();

    for (label, json, tau) in [
        ("plain", plain, tau_s),
        ("supply_rail", supply_rail, tau_s),
        ("supply_rail_slow", slow_supply_rail, 1000.0 * 1e-5),
    ] {
        let netlist = netlist::parse(json.as_bytes()).unwrap();
        let results = orbe_engine::simulate(&netlist);
        let trace = trace(&results);
        let vout = column(trace, "#net.vout");
        let mut worst = 0.0f64;
        for (row, &at) in trace.time().iter().enumerate() {
            let t = at.as_ps().saturating_sub(1_000) as f64 * 1e-12;
            let want = if at.as_ps() <= 1_000 {
                0.0
            } else {
                5.0 * (1.0 - libm::exp(-t / tau))
            };
            worst = worst.max((vout[row] - want).abs());
        }
        assert!(
            worst < 5e-4,
            "{label}: charging waveform drifted by {worst:.4e} V (over 1e-4 of 5 V swing)"
        );
    }
}

/// A decoupled supply rail that browns out from 5 V to 2 V fires `rating.supply_low` with the
/// held droop voltage and stays split-independent.
#[test]
fn supply_brownout_on_decoupled_rail_is_detected() {
    let mut doc = atmega_blink_doc();
    doc["analysis"]["transient"] = serde_json::json!({
        "stop_ps": 6_000_000_000u64,
        "max_step_ps": 100_000_000u64,
        "grid_ps": 100_000_000u64
    });
    doc["nets"].as_array_mut().unwrap().push("vin".into());
    for part in doc["parts"].as_array_mut().unwrap() {
        if part["name"] == "v1" {
            part["pins"]["p"] = "vin".into();
            part["voltage"] = serde_json::json!({
                "kind": "steps",
                "initial": { "value": 5.0, "unit": "V" },
                "events": [
                    { "t_ps": 2_000_000_000u64, "level": { "value": 2.0, "unit": "V" } }
                ]
            });
        } else if part["name"] == "u1" {
            part["ratings"] = serde_json::json!({
                "pin_current": { "value": 0.04, "unit": "A" },
                "supply_current": { "value": 0.2, "unit": "A" },
                "rail_margin": { "value": 0.5, "unit": "V" },
                "reset_voltage": { "value": 13.0, "unit": "V" },
                "supply_voltage": { "value": 6.0, "unit": "V" },
                "supply_min": { "value": 1.8, "unit": "V" }
            });
        }
    }
    doc["parts"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "name": "rsrc",
            "kind": "resistor",
            "pins": { "a": "vin", "b": "vcc" },
            "resistance": { "value": 2.0, "unit": "ohm" },
            "ratings": { "power": null }
        }),
        serde_json::json!({
            "name": "cdec",
            "kind": "capacitor",
            "pins": { "a": "vcc", "b": "gnd" },
            "capacitance": { "value": 1e-5, "unit": "F" },
            "initial": null
        }),
    ]);

    let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let batch = orbe_engine::simulate(&netlist);
    let supply_low: Vec<_> = batch
        .diagnostics()
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingSupplyLow(e) => Some(e),
            _ => None,
        })
        .collect();
    assert_eq!(supply_low.len(), 1, "{:?}", batch.diagnostics());
    assert_eq!(supply_low[0].pin.to_string(), "#u1.pin.VCC");
    assert_eq!(supply_low[0].min, 3.78);
    assert!(
        (supply_low[0].voltage - 2.0).abs() < 0.05,
        "expected brownout near 2.0 V, got {}",
        supply_low[0].voltage
    );
    assert!(
        supply_low[0].first.as_ps() >= 2_000_000_000,
        "brownout fired before source dropped: {:?}",
        supply_low[0].first
    );
    assert!(supply_low[0].over_ps.unwrap_or(0) > 3_000_000_000);

    // Advancing a session in 370 us chunks yields the exact same diagnostics and final row.
    let mut session = Session::open(netlist).unwrap();
    let mut t = 0u64;
    while session.status() == Status::Running {
        t = (t + 370_000_000).min(6_000_000_000);
        session.advance_to(Time::from_ps(t));
    }
    assert_eq!(session.diagnostics(), batch.diagnostics());
}

/// A clean output pin shorted to ground through 40 ohm reports the same current rating warning
/// when held high, and no false-positive warning when pulsed at 1% duty cycle (where RMS stays
/// well below 40 mA).
#[test]
fn shorted_clean_pin_reports_same_current_warning_and_none_extra() {
    let make_shorted = |firmware: Option<String>, stop_ps: u64| {
        let mut doc = atmega_blink_doc();
        doc["analysis"]["transient"] = serde_json::json!({
            "stop_ps": stop_ps,
            "max_step_ps": 100_000_000u64,
            "grid_ps": 500_000_000u64
        });
        doc["nets"].as_array_mut().unwrap().retain(|n| n != "vled");
        doc["parts"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["name"] != "r1" && p["name"] != "led1");
        doc["parts"].as_array_mut().unwrap().extend([
            serde_json::json!({
                "name": "rshort",
                "kind": "resistor",
                "pins": { "a": "pb5", "b": "gnd" },
                "resistance": { "value": 40.0, "unit": "ohm" },
                "ratings": { "power": null }
            }),
            serde_json::json!({
                "name": "cdec",
                "kind": "capacitor",
                "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": { "value": 1e-6, "unit": "F" },
                "initial": null
            }),
        ]);
        for part in doc["parts"].as_array_mut().unwrap() {
            if part["name"] == "u1" {
                if let Some(hex) = &firmware {
                    part["firmware"] = serde_json::json!(hex);
                }
                part["ratings"] = serde_json::json!({
                    "pin_current": { "value": 0.04, "unit": "A" },
                    "supply_current": { "value": 0.2, "unit": "A" },
                    "rail_margin": { "value": 0.5, "unit": "V" },
                    "reset_voltage": { "value": 13.0, "unit": "V" },
                    "supply_voltage": { "value": 6.0, "unit": "V" },
                    "supply_min": null
                });
            }
        }
        netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap()
    };

    // Sustained short: PB5 held high into 40 ohm draws 5 / (25 + 40) = 76.92 mA > 40 mA.
    let sustained = orbe_engine::simulate(&make_shorted(None, 50_000_000_000));
    let currents: Vec<_> = sustained
        .diagnostics()
        .iter()
        .filter_map(|d| match d {
            Diagnostic::RatingCurrent(e) => Some(e),
            _ => None,
        })
        .collect();
    assert_eq!(
        sustained.diagnostics().len(),
        1,
        "{:?}",
        sustained.diagnostics()
    );
    assert_eq!(currents.len(), 1);
    assert_eq!(currents[0].quantity.to_string(), "#u1.pin.PB5");
    let expected_i = 5.0 / (25.0 + 40.0);
    assert!(
        (currents[0].sample - expected_i).abs() < 1e-4,
        "sample {} vs {expected_i}",
        currents[0].sample
    );
    assert!(
        (currents[0].peak - expected_i).abs() < 1e-3,
        "peak {} vs {expected_i}",
        currents[0].peak
    );

    // 1% duty-cycle strobe on PB5: 1 us high (76.92 mA), ~96 us low (0 mA) -> RMS ~7.8 mA
    // (well below 40 mA). Must trigger zero `rating.current` warnings.
    let strobe_hex = intel_hex(&[
        0x9A25, // sbi DDRB, 5
        0x9A2D, // loop: sbi PORTB, 5
        0xE004, // ldi r16, 4
        0x950A, // d1: dec r16
        0xF7F1, // brne d1
        0x982D, // cbi PORTB, 5
        0xE012, // ldi r17, 2
        0xEF0F, // outer: ldi r16, 255
        0x950A, // d2: dec r16
        0xF7F1, // brne d2
        0x951A, // dec r17
        0xF7D9, // brne outer
        0xCFF4, // rjmp loop
    ]);
    let pulsed = orbe_engine::simulate(&make_shorted(Some(strobe_hex), 25_000_000_000));
    assert!(
        pulsed.diagnostics().is_empty(),
        "shorted 1% duty strobe should not trip 40 mA RMS rating: {:?}",
        pulsed.diagnostics()
    );
    let logic = pulsed.trace().unwrap().logic().unwrap();
    let pb5_idx = logic
        .signals()
        .iter()
        .position(|s| s.to_string() == "#u1.logic.PB5")
        .unwrap();
    let rises = logic
        .changes()
        .iter()
        .filter(|c| c.signal == pb5_idx && c.level == Level::High)
        .count();
    assert!(rises >= 200, "expected >= 200 strobe pulses, got {rises}");
}

/// Adding an LED to a digital output pin keeps exact nonlinear LED current and voltage.
#[test]
fn clean_wire_with_led_added_matches_led_closed_form() {
    let mut doc = atmega_blink_doc();
    doc["analysis"]["transient"] = serde_json::json!({
        "stop_ps": 50_000_000_000u64,
        "max_step_ps": 1_000_000_000u64,
        "grid_ps": 1_000_000_000u64
    });
    doc["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "cdec",
            "kind": "capacitor",
            "pins": { "a": "vcc", "b": "gnd" },
            "capacitance": { "value": 1e-5, "unit": "F" },
            "initial": null
        }));
    let netlist = netlist::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let results = orbe_engine::simulate(&netlist);
    let trace = trace(&results);
    let led_i = column(trace, "#led1.i");
    let vled = column(trace, "#net.vled");

    // Solve 5.0 - (25 + 220 + 2.115) * I - 4.427 * VT * ln(I / 6.711e-10 + 1) = 0.
    let (is, n, rs, r_tot) = (6.711e-10, 4.427, 2.115, 25.0 + 220.0 + 2.115);
    let mut i = 0.01f64;
    for _ in 0..50 {
        let vd = n * Junction::VT * libm::log(i / is + 1.0);
        let f = r_tot * i + vd - 5.0;
        let df = r_tot + n * Junction::VT / (i + is);
        i -= f / df;
    }
    let want_vled = n * Junction::VT * libm::log(i / is + 1.0) + rs * i;
    // Check steady-on rows after the first rise (at 250 ns).
    for row in 1..trace.rows() {
        assert!(
            (led_i[row] - i).abs() < 1e-6,
            "row {row}: led current {} vs {i}",
            led_i[row]
        );
        assert!(
            (vled[row] - want_vled).abs() < 1e-5,
            "row {row}: vled {} vs {want_vled}",
            vled[row]
        );
    }
}
