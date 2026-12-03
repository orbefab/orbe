//! When a rating went over and for how long do not depend on the steps the solver took. A
//! supply that sags crosses its op amp's minimum, and a voltage rating, inside steps. A clock on
//! a net of its own restarts the run at times of its own, so a sag cut at another time lands on
//! other steps. Each warning starts the same time after the cut and lasts as long.

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::timestamp::Timestamp;

const MS: u64 = 1_000_000_000;

fn val(value: f64, unit: &str) -> serde_json::Value {
    serde_json::json!({ "value": value, "unit": unit })
}

/// An op amp rated from 3 V on `vcc`, with `parts` on `vcc` and `nets`, and a 0 to 5 V clock of
/// 79 us that drives 1 nF through 1 kohm on a net of its own.
fn netlist(nets: &[&str], parts: serde_json::Value) -> serde_json::Value {
    let mut netlist = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": 6 * MS, "max_step_ps": MS / 10, "grid_ps": 6 * MS,
        } },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "in", "out", "ck", "rc"],
        "parts": [
            {
                "name": "rin", "kind": "resistor", "pins": { "a": "in", "b": "gnd" },
                "resistance": val(10_000.0, "ohm"), "ratings": { "power": null },
            },
            {
                "name": "amp", "kind": "op_amp",
                "pins": { "in_p": "in", "in_n": "out", "out": "out", "vcc": "vcc", "gnd": "gnd" },
                "gain_bandwidth": val(700_000.0, "Hz"),
                "slew_rate": val(300_000.0, "V/s"),
                "open_loop_gain": val(100_000.0, "1"),
                "input_bias_current": val(20.0e-9, "A"),
                "swing_high": val(1.5, "V"),
                "swing_low": val(0.005, "V"),
                "output_resistance": val(50.0, "ohm"),
                "short_circuit_current": val(0.04, "A"),
                "supply_current": val(1e-9, "A"),
                "input_headroom": val(0.0, "V"),
                "ratings": { "supply_min": val(3.0, "V") },
            },
            {
                "name": "ck", "kind": "voltage_source", "pins": { "p": "ck", "n": "gnd" },
                "voltage": {
                    "kind": "pulse", "initial": val(0.0, "V"), "pulsed": val(5.0, "V"),
                    "delay_ps": 1_300_000, "width_ps": 37_000_000, "period_ps": 79_000_000,
                },
            },
            {
                "name": "rck", "kind": "resistor", "pins": { "a": "ck", "b": "rc" },
                "resistance": val(1000.0, "ohm"), "ratings": { "power": null },
            },
            {
                "name": "cck", "kind": "capacitor", "pins": { "a": "rc", "b": "gnd" },
                "capacitance": val(1e-9, "F"), "initial": null,
            },
        ],
    });
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .extend(parts.as_array().unwrap().iter().cloned());
    netlist["nets"]
        .as_array_mut()
        .unwrap()
        .extend(nets.iter().map(|&net| net.into()));
    netlist
}

/// 10 uF from 5 V that 10 mA drains from `cut` for 2.4 ms and fills again from 1 ms after that,
/// so `vcc` falls and rises at 1 V/ms. A 1 Gohm from 5 V to it is rated 1 V.
fn linear(cut: u64) -> serde_json::Value {
    let pulse = |delay_ps: u64| {
        serde_json::json!({
            "kind": "pulse", "initial": val(0.0, "A"), "pulsed": val(0.01, "A"),
            "delay_ps": delay_ps, "width_ps": 2_400_000_000u64, "period_ps": 100 * MS,
        })
    };
    netlist(
        &["five"],
        serde_json::json!([
            {
                "name": "cv", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": val(10e-6, "F"), "initial": val(5.0, "V"),
            },
            { "name": "drain", "kind": "current_source", "pins": { "p": "gnd", "n": "vcc" },
              "current": pulse(cut) },
            { "name": "fill", "kind": "current_source", "pins": { "p": "vcc", "n": "gnd" },
              "current": pulse(cut + 3_400_000_000) },
            { "name": "five", "kind": "voltage_source", "pins": { "p": "five", "n": "gnd" },
              "voltage": val(5.0, "V") },
            {
                "name": "rv", "kind": "resistor", "pins": { "a": "five", "b": "vcc" },
                "resistance": val(1e9, "ohm"),
                "ratings": { "power": null, "voltage": val(1.0, "V") },
            },
        ]),
    )
}

/// A 5 V supply that drops to 2 V at `cut` for 2 ms, through 100 ohm onto 10 uF at `vcc`. The
/// 100 ohm is rated 1.5 V.
fn rc(cut: u64) -> serde_json::Value {
    netlist(
        &["vs"],
        serde_json::json!([
            {
                "name": "vs", "kind": "voltage_source", "pins": { "p": "vs", "n": "gnd" },
                "voltage": {
                    "kind": "pulse", "initial": val(5.0, "V"), "pulsed": val(2.0, "V"),
                    "delay_ps": cut, "width_ps": 2 * MS, "period_ps": 10 * MS,
                },
            },
            {
                "name": "rs", "kind": "resistor", "pins": { "a": "vs", "b": "vcc" },
                "resistance": val(100.0, "ohm"),
                "ratings": { "power": null, "voltage": val(1.5, "V") },
            },
            {
                "name": "cv", "kind": "capacitor", "pins": { "a": "vcc", "b": "gnd" },
                "capacitance": val(10e-6, "F"), "initial": null,
            },
        ]),
    )
}

/// Each warning's code and subject, when it went over after `cut`, and for how long.
fn times(netlist: serde_json::Value, cut: u64) -> Vec<(String, i64, Option<u64>)> {
    let found = orbe_engine::run(
        netlist.to_string().as_bytes(),
        Timestamp::from_unix_seconds(0),
    )
    .results
    .diagnostics()
    .to_vec();
    found
        .iter()
        .map(|diagnostic| {
            let json = serde_json::to_value(diagnostic).unwrap();
            let (first, over_ps) = match diagnostic {
                Diagnostic::RatingVoltage(excursion) => (excursion.first, excursion.over_ps),
                Diagnostic::RatingSupplyLow(excursion) => (excursion.first, excursion.over_ps),
                other => panic!("an unexpected {json}: {other:?}"),
            };
            let name = format!("{} {}", json["code"], json["refs"][0]);
            (name, first.as_ps() as i64 - cut as i64, over_ps)
        })
        .collect()
}

/// `early` and `late` name the same warnings, each starting within `ps` of the same time after
/// its cut and over within `ps` of as long.
fn assert_within(
    early: &[(String, i64, Option<u64>)],
    late: &[(String, i64, Option<u64>)],
    ps: u64,
) {
    assert_eq!(early.len(), late.len(), "{early:?} {late:?}");
    for ((name, first, over_ps), (late_name, late_first, late_over_ps)) in early.iter().zip(late) {
        assert_eq!(name, late_name);
        assert!(first.abs_diff(*late_first) <= ps, "{early:?} {late:?}");
        assert!(
            over_ps.unwrap().abs_diff(late_over_ps.unwrap()) <= ps,
            "{early:?} {late:?}"
        );
    }
}

/// A rail that falls and rises in straight lines warns the same time after the cut and for as
/// long, though the steps around each crossing differ. What is left is what the steps change in
/// the rail itself, nanovolts here, so a picosecond or two.
#[test]
fn a_linear_sag_cut_at_another_time_warns_the_same_time_after_it() {
    let early = times(linear(MS), MS);
    let late = times(linear(MS + 500_123), MS + 500_123);
    assert_within(&early, &late, 10);
    // The 1 Gohm passes 1.005 V, rounded, 1.005 ms after the cut, and the supply falls under
    // 2.995 V 2.005 ms after it. The fill brings each back 1 ms after the drain stops, plus as
    // long as it took to fall past them.
    let [(voltage, over, over_ps), (supply, low, low_ps)] = &early[..] else {
        panic!("{early:?}")
    };
    assert!(voltage.contains("#rv.v"), "{voltage}");
    assert!(supply.contains("#amp.pin.vcc"), "{supply}");
    assert!(over.abs_diff(1_005_000_000) < 100_000, "{early:?}");
    assert!(low.abs_diff(2_005_000_000) < 100_000, "{early:?}");
    assert!(
        over_ps.unwrap().abs_diff(3_790_000_000) < 100_000,
        "{early:?}"
    );
    assert!(
        low_ps.unwrap().abs_diff(1_790_000_000) < 100_000,
        "{early:?}"
    );
}

/// A rail that sags through an RC warns within a few picoseconds of the same time after the cut,
/// and of as long.
#[test]
fn an_rc_sag_cut_at_another_time_warns_the_same_time_after_it() {
    let early = times(rc(MS), MS);
    let late = times(rc(MS + 500_123), MS + 500_123);
    assert_within(&early, &late, 10);
    // The cut itself puts 3 V across the 100 ohm, so it is over from the cut.
    assert_eq!(early[0].0, "\"rating.voltage\" \"#rs.v\"");
    assert_eq!(early[0].1, 0);
    assert_eq!(early[1].0, "\"rating.supply_low\" \"#amp.pin.vcc\"");
}
