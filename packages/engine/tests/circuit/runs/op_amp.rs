//! The `op-amp-*` examples run the LMV358's values, TI SLOS263Y p7 section 6.8 at VCC 5 V.
//! Each check holds the run to a band from that table and to the law in
//! `docs/engine/netlist.md`. The circuits themselves are [`super::op_amp_sheet`].

use super::op_amp_sheet::{LoadBand, Sheet, Values};

fn lmv358() -> Sheet {
    Sheet {
        values: Values {
            gain_bandwidth: 1e6,
            slew_rate: 1e6,
            open_loop_gain: 1e5,
            input_bias_current: 1.5e-8,
            swing_high: 0.0025,
            swing_low: 0.051,
            output_resistance: 30.0,
            short_circuit_current: 0.04,
            supply_current: 1.05e-4,
        },
        write_values: false,
        swing_to_ground: false,
        swing_return: 2.5,
        loads: &[
            LoadBand {
                ohm: 10e3,
                voh_min: 4.900,
                vol_max: 0.180,
                high: "#net.h10k",
                low: "#net.l10k",
            },
            LoadBand {
                ohm: 2e3,
                voh_min: 4.700,
                vol_max: 0.300,
                high: "#net.h2k",
                low: "#net.l2k",
            },
        ],
        slew_typical: 1.0,
        slew_width: 0.20,
        gain_width_10k: 0.02,
        gain_width_200k: 0.10,
        isc_min: 0.036,
        isc_max: 0.044,
        ib_max: 250e-9,
        edges_of_high_stop: false,
    }
}

/// Circuit 1. A follower whose `in_p` sits behind 1 Mohm from 2.5 V. The bias current leaves `in_p`,
/// so `in_p` sits 15 mV above 2.5 V. The datasheet bounds it by 250 nA. The node gmin of
/// 1e-12 S takes `V(in_p)` times that from it, so 1 Mohm carries the rest. The supply carries
/// one channel's supply current, both bias currents, the gmin on `vcc`, and the share of the
/// output current the law draws from `vcc`. `in_n` is the output net, so its bias current
/// feeds the 10 kohm load too, and the output sources the rest of the load's current. Newton
/// settles that sum to `RELTOL` of it plus `ABSTOL`.
#[test]
fn the_bias_current_leaves_each_input() {
    super::op_amp_sheet::bias(&lmv358());
}

/// Circuit 1, second channel. `u2` is a follower on its own 5 V supply whose `in_p` sits behind
/// 1 Mohm from 4.95 V, within the 0.8 V bias gate of `vcc`. The gate is
/// `sg((5 - 0.8 - 4.95) / 0.05)`, about 3e-7, so the bias current falls below a thousandth of
/// `Ib`, and 1 Mohm carries little more than the node gmin. The netlist's `input_headroom` is 0,
/// which rates no common-mode ceiling.
#[test]
fn the_bias_current_turns_off_near_the_positive_rail() {
    super::op_amp_sheet::bias_off(&lmv358());
}

/// Circuit 2. Overdriven open loop into 10 kohm and 2 kohm to 2.5 V. The datasheet's bands are VOH at
/// least 4.900 V and VOL at most 0.180 V into 10 kohm, and 4.700 V and 0.300 V into 2 kohm.
#[test]
fn the_output_swings_to_its_rails() {
    super::op_amp_sheet::swing(&lmv358());
}

/// Circuit 3. A follower stepped from 0.5 V to 4.0 V at 10 us and back at 30 us. The datasheet's slew
/// rate is 1 V/us, and the band is 0.8 to 1.2 V/us. The integrator slews at `slew_rate`, and
/// the output follows it through `Ro` into 10 kohm, so it moves at `SR / (1 + Ro / 10 kohm)`.
#[test]
fn the_output_slews_at_the_slew_rate() {
    super::op_amp_sheet::slew(&lmv358());
}

/// Circuit 4. Non-inverting gain 10, 10 kohm and 90 kohm, driven by a 64-level staircase of a 10 mV
/// sine on 0.25 V for 12 periods. The gain is the ratio of the output's and the input's
/// amplitudes at `f` over the last 6 periods, so the staircase's droop cancels. One pole with
/// DC gain `A0` and unity-gain frequency `GBW` gives `A0 / sqrt((1 + A0 / 10)^2 + (f A0 /
/// GBW)^2)`. The bands are 2% at 10 kHz and 10% at 200 kHz around the single pole's value with
/// an infinite DC gain.
#[test]
fn the_closed_loop_gain_falls_with_one_pole() {
    super::op_amp_sheet::gain(&lmv358());
}

/// Circuit 5. The output held at 0 V while driven high, and at 5 V while driven low. The datasheet's
/// short-circuit current is 40 mA typical each way, and the band is 36 to 44 mA. The law
/// holds it a little past `Isc`, where its slope meets the swing. The sourced current comes
/// from `vcc` and the sunk current goes to `gnd`.
#[test]
fn the_output_current_is_limited_both_ways() {
    super::op_amp_sheet::short(&lmv358());
}

/// Circuit 6. Open-loop comparators against 2.5 V, run on every accepted step. A 1 mA current into
/// 2 uF ramps the input at 500 V/s from 1 ms to 11 ms and back down to 21 ms. The square is
/// 0 V and 5 V at 10 kHz. The hysteresis circuit puts the ramp through 10 kohm into `in_p`,
/// with 100 kohm from the output, so `in_p` reaches 2.5 V when the ramp is
/// `2.75 - 0.1 * V(out)`. Each run has no diagnostic, no accepted step shorter than 5 ps, and
/// no transition over 2000 steps.
///
/// Each output crosses 2.5 V after `in_p` does by what one pole allows. The integrator waits
/// past a rail, at most where the clamp carries the whole slew current,
/// `0.1 + 0.01 * ln(exp(SR / 1e5) - 1)`, 0.2 V at 1 V/us. On the square that is a slew at
/// 1 V/us. On the ramp the difference grows at 500 V/s and stays in the linear range. With
/// hysteresis `in_p` ramps above 400 V/s, and the output's rise feeds it, so the delay is under
/// the ramp delay at 400 V/s and over the slew.
#[test]
fn a_comparator_switches_in_few_steps_at_its_threshold() {
    super::op_amp_sheet::comparators(&lmv358());
}

/// An LM358-shaped comparator on 5 V, whose output needs both inputs in range. The differential
/// stage stays the ideal law, so the output still follows which input is higher.
fn comparator(headroom: f64, vp: f64, vn: f64) -> (Vec<orbe_engine::diagnostic::Diagnostic>, f64) {
    comparator_on(5.0, headroom, vp, vn, serde_json::json!({}))
}

/// [`comparator`] on `supply`, with the op-amp's fields in `extra`.
fn comparator_on(
    supply: f64,
    headroom: f64,
    vp: f64,
    vn: f64,
    extra: serde_json::Value,
) -> (Vec<orbe_engine::diagnostic::Diagnostic>, f64) {
    let doc = comparator_doc(supply, headroom, vp, vn, extra);
    let netlist = orbe_engine::netlist::parse(&serde_json::to_vec(&doc).unwrap())
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    let results = orbe_engine::simulate(&netlist);
    let op = results
        .observations()
        .op()
        .unwrap_or_else(|| panic!("{:?}", results.diagnostics()));
    let out = op.values[&"#net.out".parse().unwrap()].get();
    (results.diagnostics().to_vec(), out)
}

/// The netlist [`comparator_on`] solves.
fn comparator_doc(
    supply: f64,
    headroom: f64,
    vp: f64,
    vn: f64,
    extra: serde_json::Value,
) -> serde_json::Value {
    let value = |number: f64, unit: &str| serde_json::json!({ "value": number, "unit": unit });
    let source = |name: &str, net: &str, volts: f64| {
        serde_json::json!({
            "name": name,
            "kind": "voltage_source",
            "pins": { "p": net, "n": "gnd" },
            "voltage": value(volts, "V"),
        })
    };
    let mut doc = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "op": {} },
        "ground": "gnd",
        "nets": ["gnd", "vcc", "inp", "inn", "out"],
        "parts": [
            source("vs", "vcc", supply),
            source("vp", "inp", vp),
            source("vn", "inn", vn),
            {
                "name": "load",
                "kind": "resistor",
                "pins": { "a": "out", "b": "gnd" },
                "resistance": value(10_000.0, "ohm"),
                "ratings": { "power": null },
            },
            {
                "name": "u1",
                "kind": "op_amp",
                "pins": { "in_p": "inp", "in_n": "inn", "out": "out", "vcc": "vcc", "gnd": "gnd" },
                "gain_bandwidth": value(1e6, "Hz"),
                "slew_rate": value(1e6, "V/s"),
                "open_loop_gain": value(1e5, "1"),
                "input_bias_current": value(1.5e-8, "A"),
                "swing_high": value(0.0025, "V"),
                "swing_low": value(0.051, "V"),
                "output_resistance": value(30.0, "ohm"),
                "short_circuit_current": value(0.04, "A"),
                "supply_current": value(1.05e-4, "A"),
                "input_headroom": value(headroom, "V"),
            },
        ],
    });
    for (field, value) in extra.as_object().unwrap() {
        doc["parts"][4][field] = value.clone();
    }
    doc
}

fn warned_pins(found: &[orbe_engine::diagnostic::Diagnostic]) -> Vec<String> {
    found
        .iter()
        .map(|diagnostic| {
            assert_eq!(diagnostic.code(), "rating.voltage", "{diagnostic:?}");
            diagnostic.refs()[0].to_string()
        })
        .collect()
}

/// Both inputs at 4 V on a 5 V supply sit above a 1.5 V headroom. The output is still the
/// comparison. A pin exactly on 3.5 V is inside, and so is 4.2 V at the LMV358's
/// 0.8 V headroom. Headroom 0 rates no ceiling, so an input above the supply does not warn.
#[test]
fn an_input_above_the_common_mode_range_warns_and_the_stage_still_compares() {
    use orbe_engine::diagnostic::{Diagnostic, VoltageExcursion};
    use orbe_model::Time;

    let (both, out) = comparator(1.5, 4.0, 3.9);
    assert_eq!(
        warned_pins(&both),
        ["#u1.pin.in_n", "#u1.pin.in_p"],
        "{both:?}"
    );
    assert!(out > 4.5, "{out}");
    let Diagnostic::RatingVoltage(excursion) = &both[1] else {
        unreachable!();
    };
    let VoltageExcursion {
        low,
        high,
        peak,
        first,
        over_ps,
        ..
    } = excursion.as_ref();
    assert_eq!(low, &None);
    assert_eq!(high, &Some(3.5));
    assert_eq!(peak, &4.0);
    assert_eq!((first, over_ps), (&Time::ZERO, &None));
    let message = serde_json::to_value(&both[1]).unwrap()["message"].clone();
    assert_eq!(
        message,
        "#u1.pin.in_p reaches 4 V over the chip's ground, above its 3.5 V input range, where the output is undefined"
    );

    let (inverted, low_out) = comparator(1.5, 3.9, 4.0);
    assert_eq!(warned_pins(&inverted), ["#u1.pin.in_n", "#u1.pin.in_p"]);
    assert!(low_out < 0.2, "{low_out}");

    let (edge, _) = comparator(1.5, 3.5, 3.5);
    assert!(edge.is_empty(), "{edge:?}");

    let (one, one_out) = comparator(1.5, 4.0, 2.5);
    assert_eq!(warned_pins(&one), ["#u1.pin.in_p"]);
    assert!(one_out > 4.5, "{one_out}");

    let (typical, _) = comparator(0.8, 4.2, 2.5);
    assert!(typical.is_empty(), "{typical:?}");
    let (rounded_typical, _) = comparator(0.8, 4.201, 2.5);
    assert!(rounded_typical.is_empty(), "{rounded_typical:?}");
    let (past_typical, _) = comparator(0.8, 4.21, 2.5);
    assert_eq!(warned_pins(&past_typical), ["#u1.pin.in_p"]);

    let (unrated, _) = comparator(0.0, 6.0, 2.5);
    assert!(unrated.is_empty(), "{unrated:?}");
    let (on_one_volt, _) = comparator(1.0, 4.0, 2.5);
    assert!(on_one_volt.is_empty(), "{on_one_volt:?}");
    let (rounded_one_volt, _) = comparator(1.0, 4.001, 2.5);
    assert!(rounded_one_volt.is_empty(), "{rounded_one_volt:?}");
    let (past_one_volt, _) = comparator(1.0, 4.01, 2.5);
    assert_eq!(warned_pins(&past_one_volt), ["#u1.pin.in_p"]);
}

/// The LM358's own limits, TI SLOS068AB sections 5.1 and 7.3.3: one input in range is enough,
/// either input takes 32 V whatever the supply, and -0.3 V is the floor.
fn lm358(supply: f64, vp: f64, vn: f64) -> Vec<orbe_engine::diagnostic::Diagnostic> {
    let volts = |number: f64| serde_json::json!({ "value": number, "unit": "V" });
    let extra = serde_json::json!({
        "inputs_in_range": "one",
        "ratings": {
            "supply_min": volts(3.0),
            "input_below_gnd": volts(0.3),
            "input_voltage": volts(32.0),
        },
    });
    comparator_on(supply, 1.5, vp, vn, extra).0
}

/// A comparator with one input in range is sound however high the other goes. Once both are above
/// `V(vcc) - 1.5 V` one warning names the pair, with the lower input's voltage.
#[test]
fn one_input_in_range_is_enough_where_the_sheet_says_so() {
    use orbe_engine::diagnostic::Severity;

    for (vp, vn) in [
        (1.5, 4.63),
        (4.63, 1.5),
        (1.5, 12.0),
        (3.5, 5.0),
        (0.0, 32.0),
    ] {
        let found = lm358(5.0, vp, vn);
        assert!(found.is_empty(), "{vp} {vn}: {found:?}");
    }

    for (vp, vn) in [(4.0, 3.9), (3.9, 4.0)] {
        let found = lm358(5.0, vp, vn);
        let [one] = found.as_slice() else {
            panic!("{vp} {vn}: {found:?}");
        };
        assert_eq!(one.severity(), Severity::Warning);
        let refs: Vec<String> = one.refs().iter().map(ToString::to_string).collect();
        assert_eq!(refs, ["#u1.pin.in_p", "#u1.pin.in_n"]);
        assert_eq!(
            one.message_with(&|r| r.to_string()),
            "#u1.pin.in_p and #u1.pin.in_n both reach 3.9 V over the chip's ground, above their 3.5 V input range, where the output is undefined"
        );
    }
}

/// The absolute limits stay per input, and are called ratings.
#[test]
fn an_input_past_its_own_maximum_warns_whatever_the_other_reads() {
    let high = lm358(5.0, 33.0, 1.0);
    assert_eq!(warned_pins(&high), ["#u1.pin.in_p"]);
    assert_eq!(
        high[0].message_with(&|r| r.to_string()),
        "#u1.pin.in_p reaches 33 V over the chip's ground, outside its -0.3 V to 32 V rating"
    );
    let low = lm358(5.0, 1.0, -0.5);
    assert_eq!(warned_pins(&low), ["#u1.pin.in_n"]);
}

/// A supply below the part's minimum gives it no output to be wrong, so inputs that lead the
/// supply up do not warn of the range.
#[test]
fn the_input_range_is_judged_once_the_part_has_its_supply() {
    let ranged = |supply| {
        let found = lm358(supply, 2.0, 1.9);
        let ranged = |d: &&orbe_engine::diagnostic::Diagnostic| {
            d.message_with(&|r| r.to_string()).contains("input range")
        };
        found.iter().filter(ranged).count()
    };
    assert_eq!([0.0, 1.0, 2.9, 3.0, 3.4].map(ranged), [0, 0, 0, 1, 0]);
}

/// The LMV358's floor is a rating, TI SLOS263Y section 6.1, and its input range is not one. A
/// spell under the floor and a spell over the range are two warnings, each with its own time.
#[test]
fn the_floor_and_the_input_range_each_count_their_own_spell() {
    let volts = |number: f64| serde_json::json!({ "value": number, "unit": "V" });
    let messages = |before: f64, after: f64| {
        let steps = serde_json::json!({
            "kind": "steps",
            "initial": volts(before),
            "events": [{ "t_ps": 2_000_000_000_u64, "level": volts(after) }],
        });
        let extra = serde_json::json!({ "ratings": { "input_below_gnd": volts(0.2) } });
        let mut doc = comparator_doc(5.0, 0.8, 1.0, 1.0, extra);
        doc["parts"][1]["voltage"] = steps;
        doc["analysis"] = serde_json::json!({
            "transient": { "stop_ps": 4_000_000_000_u64, "max_step_ps": 1_000_000_u64, "grid_ps": 1_000_000_u64 }
        });
        let netlist = orbe_engine::netlist::parse(&serde_json::to_vec(&doc).unwrap())
            .unwrap_or_else(|errors| panic!("{errors:?}"));
        orbe_engine::simulate(&netlist)
            .diagnostics()
            .iter()
            .map(|d| d.message_with(&|r| r.to_string()))
            .collect::<Vec<_>>()
    };
    let floor = "#u1.pin.in_p reaches -0.4 V over the chip's ground, outside its -0.2 V floor for 2000000000 ps";
    let range = "#u1.pin.in_p reaches 4.55 V over the chip's ground for 2000000000 ps, above its 4.2 V input range, where the output is undefined";
    assert_eq!(messages(1.0, 4.1), [""; 0]);
    assert_eq!(messages(-0.4, 1.0), [floor]);
    assert_eq!(messages(1.0, 4.55), [range]);
    assert_eq!(messages(-0.4, 4.55), [floor, range]);
}
