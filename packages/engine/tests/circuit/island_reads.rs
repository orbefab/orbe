//! Readings across a long step whose nonlinear parts move far between its ends, held to the
//! same circuit stepped no longer than 100 ns. Each holds every column's rows and envelope to
//! 0.1% of its span, with floors of 1 nV, 1 pA and 1 pW. With the rail island on, such a step is
//! one exact step of milliseconds whose rows inside are read from its closed form, and a part
//! that changes regime inside it must send those rows to Newton's method. With it off, plain
//! BDF2 holds the same bar.

use orbe_engine::run_folder::Results;
use orbe_engine::trace::Trace;
use orbe_engine::{Session, Status};
use orbe_model::Time;
use serde_json::{Value, json};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

fn val(value: f64, unit: &str) -> Value {
    json!({ "value": value, "unit": unit })
}

fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": val(ohm, "ohm"), "ratings": { "power": null },
    })
}

fn capacitor(name: &str, a: &str, farad: f64) -> Value {
    json!({
        "name": name, "kind": "capacitor", "pins": { "a": a, "b": "gnd" },
        "capacitance": val(farad, "F"), "initial": null,
    })
}

/// A source on `src` that starts at `initial` and steps to each level at its time.
fn steps(initial: f64, events: &[(u64, f64)]) -> Value {
    let events: Vec<Value> = (events.iter())
        .map(|&(at, level)| json!({ "t_ps": at, "level": val(level, "V") }))
        .collect();
    json!({
        "name": "v1", "kind": "voltage_source", "pins": { "p": "src", "n": "gnd" },
        "voltage": { "kind": "steps", "initial": val(initial, "V"), "events": events },
    })
}

/// A source on `src` that steps from `from` to 0 V at 1 ms.
fn falling(from: f64) -> Value {
    steps(from, &[(MS, 0.0)])
}

fn diode(anode: &str, cathode: &str, series: f64) -> Value {
    json!({
        "name": "d1", "kind": "diode", "pins": { "anode": anode, "cathode": cathode },
        "saturation_current": val(1e-14, "A"), "emission_coefficient": val(1.0, "1"),
        "series_resistance": val(series, "ohm"),
        "ratings": { "current": null, "power": null },
    })
}

fn regulator(input: &str, output: &str, quiescent: f64) -> Value {
    json!({
        "name": "u1", "kind": "linear_regulator",
        "pins": { "in": input, "out": output, "gnd": "gnd" },
        "output_voltage": val(3.3, "V"), "line_regulation": val(1e-4, "1"),
        "output_resistance": val(0.00125, "ohm"), "dropout_voltage": val(1.0, "V"),
        "dropout_resistance": val(0.15, "ohm"), "current_limit": val(1.2, "A"),
        "quiescent_current": val(quiescent, "A"), "ground_current_ratio": val(0.0, "1"),
        "ratings": { "current": null, "power": null },
    })
}

/// A source holding `net` at `volts`.
fn source(name: &str, net: &str, volts: f64) -> Value {
    json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
        "voltage": val(volts, "V"),
    })
}

/// An op-amp on `vcc` with inputs `in_p` and `in_n`, driving `out`, that draws 15 nA at each
/// input until the input nears `vcc`.
fn op_amp((in_p, in_n): (&str, &str), output_resistance: f64, short_circuit: f64) -> Value {
    json!({
        "name": "u1", "kind": "op_amp",
        "pins": { "in_p": in_p, "in_n": in_n, "out": "out", "vcc": "vcc", "gnd": "gnd" },
        "input_headroom": val(0.0, "V"), "gain_bandwidth": val(1e6, "Hz"),
        "slew_rate": val(1e6, "V/s"), "open_loop_gain": val(1e5, "1"),
        "input_bias_current": val(1.5e-8, "A"), "swing_high": val(0.0025, "V"),
        "swing_low": val(0.051, "V"), "output_resistance": val(output_resistance, "ohm"),
        "short_circuit_current": val(short_circuit, "A"), "supply_current": val(1.05e-4, "A"),
    })
}

fn netlist(nets: &[&str], parts: Vec<Value>, (stop, max_step, grid): (u64, u64, u64)) -> Value {
    let mut names = vec!["gnd"];
    names.extend(nets);
    json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": { "stop_ps": stop, "max_step_ps": max_step, "grid_ps": grid } },
        "ground": "gnd",
        "nets": names,
        "parts": parts,
    })
}

/// `netlist` with its steps held to 100 ns.
fn fine(netlist: &Value) -> Value {
    let mut fine = netlist.clone();
    fine["analysis"]["transient"]["max_step_ps"] = json!(100 * US / 1000);
    fine
}

fn run(netlist: &Value) -> Results {
    let netlist = orbe_engine::netlist::parse(netlist.to_string().as_bytes()).unwrap();
    orbe_engine::simulate(&netlist)
}

/// The floor of a column in its own unit, by the quantity its reference names last.
fn floor(column: &str) -> f64 {
    match column.rsplit('.').next() {
        Some("i" | "iin" | "iout") => 1e-12,
        Some("p") => 1e-12,
        _ => 1e-9,
    }
}

/// Every column's furthest row and envelope from the reference's, over the bar, worst first.
fn misses(run: &Trace, reference: &Trace) -> Vec<(f64, String)> {
    assert_eq!(run.columns(), reference.columns());
    assert_eq!(run.time(), reference.time());
    let mut out = Vec::new();
    for (c, column) in run.columns().iter().enumerate() {
        let name = column.to_string();
        let values = reference.column(c);
        let (lo, hi) = (reference.min_column(c), reference.max_column(c));
        let least = lo.iter().copied().fold(f64::INFINITY, f64::min);
        let most = hi.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let bar = (1e-3 * (most - least)).max(floor(&name));
        let apart = |a: &[f64], b: &[f64]| {
            a.iter()
                .zip(b)
                .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()))
        };
        let rows = apart(run.column(c), values);
        let envelope = apart(run.min_column(c), lo).max(apart(run.max_column(c), hi));
        out.push((rows.max(envelope) / bar, name));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}

/// Each column's integral at each of `times`, in its unit times picoseconds, read by a live
/// session that stops there, as a viewer does between steps.
fn integrals(netlist: &Value, times: &[Time]) -> Vec<Vec<f64>> {
    let netlist = orbe_engine::netlist::parse(netlist.to_string().as_bytes()).unwrap();
    let mut session = Session::open(netlist).unwrap();
    let mut out = Vec::new();
    for &at in times {
        let status = session.advance_to(at);
        assert!(status == Status::Running || at == *times.last().unwrap());
        let probe = session.probe().unwrap();
        assert_eq!(probe.at(), at);
        out.push(probe.integrals().to_vec());
    }
    out
}

/// Every column's furthest integral over a grid interval from the reference's, over 0.1% of its
/// span, or its floor, times the interval, worst first.
fn integral_misses(run: &[Vec<f64>], reference: &[Vec<f64>], trace: &Trace) -> Vec<(f64, String)> {
    let times = trace.time();
    let mut out = Vec::new();
    for (c, column) in trace.columns().iter().enumerate() {
        let name = column.to_string();
        let least = trace
            .min_column(c)
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let most = trace
            .max_column(c)
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let bar = (1e-3 * (most - least)).max(floor(&name));
        let mut worst = 0.0f64;
        for k in 1..times.len() {
            let dt = (times[k].as_ps() - times[k - 1].as_ps()) as f64;
            let a = run[k][c] - run[k - 1][c];
            let b = reference[k][c] - reference[k - 1][c];
            worst = worst.max((a - b).abs() / (bar * dt));
        }
        out.push((worst, name));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}

/// Holds `netlist`'s rows and envelope, and with `integrals` each grid interval's integral, to
/// the bar against the reference.
fn assert_holds(netlist: &Value, integrals: bool) {
    let fine = fine(netlist);
    let (reference, results) = (run(&fine), run(netlist));
    let codes = |results: &Results| {
        let codes = results.diagnostics().iter().map(|d| d.code());
        codes.collect::<Vec<_>>()
    };
    assert_eq!(codes(&results), codes(&reference));
    let (reference, results) = (reference.trace().unwrap(), results.trace().unwrap());
    let misses = misses(results, reference);
    assert!(
        misses[0].0 <= 1.0,
        "rows and envelope: {:?}",
        &misses[..misses.len().min(5)]
    );
    if !integrals {
        return;
    }
    let times = reference.time();
    let island = self::integrals(netlist, times);
    let plain = self::integrals(&fine, times);
    let misses = integral_misses(&island, &plain, reference);
    assert!(
        misses[0].0 <= 1.0,
        "integrals: {:?}",
        &misses[..misses.len().min(5)]
    );
}

/// Holds `netlist` as [`assert_holds`] does with its integrals, with the rail island on. Plain
/// BDF2 itself misses these by more than the bar, so with the island off they hold nothing.
fn assert_island_holds(netlist: &Value) {
    if cfg!(feature = "rail-island") {
        assert_holds(netlist, true);
    }
}

/// 2 V into 100 uF through 1 ohm that falls to 0 V at 1 ms, with a diode on the rail behind
/// 1 Mohm. The diode conducts 1.5 uA at the cut and is off 2 ms later, so a step across the
/// decay starts with it on and lands with it off.
#[test]
fn a_diode_that_turns_off_inside_a_step_reads_its_curve() {
    let parts = vec![
        falling(2.0),
        resistor("r_load", "src", "rail", 1.0),
        capacitor("c1", "rail", 100e-6),
        resistor("r_led", "rail", "anode", 1e6),
        diode("anode", "gnd", 1.0),
    ];
    let netlist = netlist(&["src", "rail", "anode"], parts, (5 * MS, 2 * MS, 50 * US));
    assert_holds(&netlist, true);
}

/// The same with 1.5 V into 2 mF through 0.05 ohm and the diode behind 100 kohm.
#[test]
fn a_diode_behind_a_slow_rail_reads_its_curve() {
    let parts = vec![
        falling(1.5),
        resistor("r_load", "src", "rail", 0.05),
        capacitor("c1", "rail", 2e-3),
        resistor("r_led", "rail", "anode", 1e5),
        diode("anode", "gnd", 1.0),
    ];
    let netlist = netlist(&["src", "rail", "anode"], parts, (5 * MS, 2 * MS, 50 * US));
    assert_holds(&netlist, true);
}

/// 5 V into 2 mF through 0.05 ohm that falls to 0 V at 1 ms, feeding a regulator through
/// 50 kohm. As the rail decays the regulator's input falls through its dropout, where its ground
/// current, 50 uA, is a nonlinear current of its input and the drop it makes across 50 kohm sets
/// the input's voltage.
#[test]
fn a_regulator_in_dropout_reads_its_ground_current() {
    let parts = vec![
        falling(5.0),
        resistor("r_load", "src", "rail", 0.05),
        capacitor("c1", "rail", 2e-3),
        resistor("r_sense", "rail", "reg_in", 5e4),
        regulator("reg_in", "reg_out", 50e-6),
        resistor("r_out", "reg_out", "gnd", 1e6),
    ];
    let netlist = netlist(
        &["src", "rail", "reg_in", "reg_out"],
        parts,
        (5 * MS, 2 * MS, 50 * US),
    );
    assert_holds(&netlist, true);
}

/// 5 V into 2 mF through 0.05 ohm that falls to 0 V at 1 ms, powering through 10 kohm an
/// op-amp that follows 1 V into 10 kohm. As the rail decays its output falls out of the
/// follower onto the rail, and the share of its output current its supply carries, a
/// nonlinear current of its pins, moves its supply pin's voltage.
#[test]
fn an_op_amp_on_a_falling_rail_reads_its_supply_current() {
    let parts = vec![
        falling(5.0),
        resistor("r_load", "src", "rail", 0.05),
        capacitor("c1", "rail", 2e-3),
        resistor("r_sense", "rail", "vcc", 1e4),
        source("vref", "inp", 1.0),
        op_amp(("inp", "out"), 30.0, 0.04),
        resistor("r_out", "out", "gnd", 1e4),
    ];
    let netlist = netlist(
        &["src", "rail", "vcc", "inp", "out"],
        parts,
        (5 * MS, 2 * MS, 50 * US),
    );
    assert_holds(&netlist, true);
}

/// The follower above behind 1 ohm, loaded by 33 ohm. Its output sources 30 mA, two thousand
/// times the 15 nA its input draws, and as the rail falls past its input the bias current turns
/// off while the output current falls with the rail.
#[test]
fn a_follower_sourcing_30_ma_reads_its_input_s_bias_current() {
    let parts = vec![
        falling(5.0),
        resistor("r_load", "src", "rail", 0.05),
        capacitor("c1", "rail", 2e-3),
        resistor("r_sense", "rail", "vcc", 1.0),
        source("vref", "inp", 1.0),
        op_amp(("inp", "out"), 1.0, 0.05),
        resistor("r_out", "out", "gnd", 33.0),
    ];
    let netlist = netlist(
        &["src", "rail", "vcc", "inp", "out"],
        parts,
        (5 * MS, 2 * MS, 50 * US),
    );
    assert_holds(&netlist, true);
}

/// A comparator on the same rail behind 1 ohm, its output pulled to 5 V through 150 ohm and
/// sinking 33 mA, with 1 V on its plus input through 100 kohm and 2 V on its minus input. As the
/// rail falls past each input the input's 15 nA turns off, which moves the plus input by 1.5 mV.
#[test]
fn a_comparator_sinking_33_ma_reads_its_inputs_bias_current() {
    let parts = vec![
        falling(5.0),
        resistor("r_load", "src", "rail", 0.05),
        capacitor("c1", "rail", 2e-3),
        resistor("r_sense", "rail", "vcc", 1.0),
        source("vp_src", "vref_p", 1.0),
        resistor("r_in", "vref_p", "inp", 1e5),
        source("vn_src", "inn", 2.0),
        source("vpull_src", "vpull", 5.0),
        op_amp(("inp", "inn"), 1.0, 0.04),
        resistor("r_out", "vpull", "out", 150.0),
    ];
    let netlist = netlist(
        &["src", "rail", "vcc", "vref_p", "inp", "inn", "vpull", "out"],
        parts,
        (5 * MS, 2 * MS, 50 * US),
    );
    assert_holds(&netlist, true);
}

/// A pin's 5 V pulse from 1 ms to 3 ms through 101 ohm into 5 uF, clamped by a diode to 4.35 V
/// behind 0.01 ohm. The rail reaches the clamp near the pulse's end, and the clamp turns on
/// inside a step that does not bend: off at its start and conducting at its landing, whose
/// slope overstates how far the rail's departure from its line moves the clamp's current.
/// Plain BDF2 misses the clamp's power by 1.2 times the bar.
#[test]
fn a_clamp_that_turns_on_inside_a_step_reads_its_integral() {
    let parts = vec![
        steps(0.0, &[(MS, 5.0), (3 * MS, 0.0)]),
        resistor("ra", "src", "r1", 101.0),
        capacitor("ca", "r1", 5e-6),
        source("vcl_src", "vcl", 4.35),
        diode("r1", "vcl", 0.01),
    ];
    let netlist = netlist(&["src", "r1", "vcl"], parts, (5 * MS, 2 * MS, 50 * US));
    assert_island_holds(&netlist);
}

/// 1000 V at 1 ms through 1 ohm into 100 uF and through 1 ohm into 300 uF, the first clamped by
/// a diode to 999.35 V behind 0.01 ohm. The clamp turns on as the rail nears its end, across
/// bent steps whose rows it changes regime between. Plain BDF2 misses its power by 2.3 times
/// the bar.
#[test]
fn a_clamp_that_turns_on_across_bent_steps_reads_its_integral() {
    let parts = vec![
        steps(0.0, &[(MS, 1000.0)]),
        resistor("ra0", "src", "r0", 1.0),
        capacitor("ca0", "r0", 100e-6),
        resistor("ra1", "src", "r1", 1.0),
        capacitor("ca1", "r1", 300e-6),
        source("vcl_src", "vcl", 999.35),
        diode("r0", "vcl", 0.01),
    ];
    let netlist = netlist(
        &["src", "r0", "r1", "vcl"],
        parts,
        (5 * MS, 5 * MS, 50 * US),
    );
    assert_island_holds(&netlist);
}

/// 48 V at 1 ms behind 0.05 ohm onto seven rails, each through 1 ohm, of 1 uF to 900 uF, the
/// fastest clamped by a diode to 47.35 V. A step across the charge takes the most rows a step
/// may, and still leaves its trapezoid off the rails' closed form.
#[test]
fn seven_rails_past_the_most_rows_read_their_integrals() {
    let mut parts = vec![
        steps(0.0, &[(MS, 48.0)]),
        resistor("r_src", "src", "bus", 0.05),
    ];
    let farads = [1e-6, 15e-6, 35e-6, 80e-6, 180e-6, 400e-6, 900e-6];
    let rails: Vec<String> = (0..farads.len()).map(|k| format!("r{k}")).collect();
    for (k, (rail, farad)) in rails.iter().zip(farads).enumerate() {
        parts.push(resistor(&format!("ra{k}"), "bus", rail, 1.0));
        parts.push(capacitor(&format!("ca{k}"), rail, farad));
    }
    parts.push(source("vcl_src", "vcl", 47.35));
    parts.push(diode("r0", "vcl", 0.01));
    let mut nets = vec!["src", "bus", "vcl"];
    nets.extend(rails.iter().map(String::as_str));
    let netlist = netlist(&nets, parts, (5 * MS, 5 * MS, 50 * US));
    assert_holds(&netlist, true);
}

/// A pin's 5 V pulse from 1 ms to 15 ms behind 0.2 ohm onto eight rails of time constants
/// from 3 ms down to 1 us, in steps of up to 20 ms, with a diode from 0.52 V into the slowest,
/// which conducts microamperes as that rail nears 0 V. Steps across the pulse's edges take the
/// most rows a step may and still leave their trapezoid off the rails' closed form.
#[test]
fn eight_rails_past_the_most_rows_read_their_integrals() {
    let mut parts = vec![
        steps(0.0, &[(MS, 5.0), (15 * MS, 0.0)]),
        resistor("r_src", "src", "bus", 0.2),
    ];
    let taus = [3e-3, 1e-3, 3e-4, 1e-4, 3e-5, 1e-5, 3e-6, 1e-6];
    let rails: Vec<String> = (0..taus.len()).map(|k| format!("r{k}")).collect();
    for (k, (rail, tau)) in rails.iter().zip(taus).enumerate() {
        let ohm = if k == 0 {
            1.0
        } else {
            10.0 * f64::from(1 << k)
        };
        parts.push(resistor(&format!("ra{k}"), "bus", rail, ohm));
        parts.push(capacitor(&format!("ca{k}"), rail, tau / ohm));
    }
    parts.push(source("vcl_src", "vcl", 0.52));
    parts.push(diode("vcl", "r0", 0.01));
    let mut nets = vec!["src", "bus", "vcl"];
    nets.extend(rails.iter().map(String::as_str));
    let netlist = netlist(&nets, parts, (40 * MS, 20 * MS, 500 * US));
    assert_holds(&netlist, true);
}

/// 5 V onto 100 uF through 1 ohm at 1 ms, in steps of up to 5 ms: the charge, 100 us long, is
/// inside one step, and a session that stops inside it reads each column's integral there.
#[test]
fn a_stop_inside_a_long_step_reads_its_integrals() {
    let source = json!({
        "name": "v1", "kind": "voltage_source", "pins": { "p": "src", "n": "gnd" },
        "voltage": {
            "kind": "steps", "initial": val(0.0, "V"),
            "events": [{ "t_ps": MS, "level": val(5.0, "V") }],
        },
    });
    let parts = vec![
        source,
        resistor("r1", "src", "rail", 1.0),
        capacitor("c1", "rail", 100e-6),
    ];
    let netlist = netlist(&["src", "rail"], parts, (10 * MS, 5 * MS, 100 * US));
    assert_holds(&netlist, true);
}

/// `regulator-load-step` with its load step at 2.8 ohm: 1.18 A against the regulator's 1.2 A
/// limit, so the landing right after the edge stands at the limit's knee. Its integral over each
/// step is what `island-check` holds. Over a grid interval plain BDF2 itself misses `rl`'s power
/// by 1.3 times the bar, so the interval's integrals are held only with the island on.
#[test]
fn a_load_step_at_the_current_limit_reads_its_integrals() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/circuits/regulator-load-step/netlist.json"
    );
    let mut netlist: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let parts = netlist["parts"].as_array_mut().unwrap();
    let rl2 = parts.iter_mut().find(|part| part["name"] == "rl2").unwrap();
    rl2["resistance"]["value"] = json!(2.8);
    assert_holds(&netlist, cfg!(feature = "rail-island"));
}
