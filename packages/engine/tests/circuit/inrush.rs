//! A discharged 10 uF behind 0.2 ohm, closed onto a 5 V source rated 0.5 A peak, draws 25 A
//! that decays in 2 us. The source's `rating.current` warns from the moment of the close,
//! whether a switch's scheduled edge or a relay's contact, a chip's edge, closes it.
//!
//! The peak is at the close itself, which only the restart solve there reads. Two rails 10 uV
//! apart, joined by a switch, show it. The first step after the close reads 1% under the
//! peak, and the peak still warns and reaches the envelope. A source with no series resistance
//! that jumps across a capacitor is the exception, since its restart reads only the hold's
//! charge.

use crate::common::simulate;
use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::{Diagnostic, Severity};
use orbe_engine::logic::Level;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Appended, Contact};
use orbe_engine::run_folder::Results;
use orbe_engine::{Input, Session, Setting, Status};
use orbe_model::Time;
use serde_json::Value;

const OHM: f64 = 0.2;
const FARAD: f64 = 10e-6;
const LIMIT: f64 = 0.5;
const CLOSE_PS: u64 = 100_000_000;
const STOP_PS: u64 = 20_000_000_000;

fn netlist(nets: &str, closer: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": {STOP_PS}, "max_step_ps": 100000000, "grid_ps": 100000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "vcc", "cap"{nets}],
      "parts": [
        {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
          "voltage": {{ "value": 5.0, "unit": "V" }},
          "ratings": {{ "current": {{ "value": {LIMIT:?}, "unit": "A", "basis": "peak" }} }} }},
        {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "cap", "b": "gnd" }},
          "capacitance": {{ "value": {FARAD:?}, "unit": "F" }},
          "initial": {{ "value": 0.0, "unit": "V" }} }},
        {closer}
      ]
    }}"#
    )
}

fn switch(name: &str, a: &str, b: &str, ohm: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "switch", "pins": {{ "a": "{a}", "b": "{b}" }},
          "on_resistance": {{ "value": {ohm:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
          "initial": "open", "events": [{{ "t_ps": {CLOSE_PS}, "state": "closed" }}],
          "bounce": null }}"#
    )
}

/// A switch closes at `CLOSE_PS`, a scheduled edge.
fn switched() -> String {
    netlist("", &switch("sw1", "vcc", "cap", OHM))
}

/// A switch powers a relay's coil from its own source at `CLOSE_PS`, and the contact closes
/// about 10 ms later, when the coil's current reaches pull-in.
fn relayed() -> String {
    let relay = format!(
        r#"{{ "name": "k1", "kind": "relay",
          "pins": {{ "coil_a": "vc", "coil_b": "coil", "com": "vcc", "no": "cap", "nc": "nc" }},
          "inductance": {{ "value": 0.505, "unit": "H" }},
          "coil_resistance": {{ "value": 70.0, "unit": "ohm" }},
          "pull_in_current": {{ "value": 0.05357142857142857, "unit": "A" }},
          "drop_out_current": {{ "value": 0.007142857142857143, "unit": "A" }},
          "on_resistance": {{ "value": {OHM:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e8, "unit": "ohm" }} }}"#
    );
    let parts = [
        r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "vc", "n": "gnd" },
          "voltage": { "value": 5.0, "unit": "V" } }"#
            .to_string(),
        switch("s1", "coil", "gnd", 0.1),
        relay,
        r#"{ "name": "rnc", "kind": "resistor", "pins": { "a": "nc", "b": "gnd" },
          "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }"#
            .to_string(),
    ];
    netlist(r#", "vc", "coil", "nc""#, &parts.join(",\n"))
}

/// When the relay's contact closed.
fn contact_closed(results: &Results) -> u64 {
    let logic = results.trace().unwrap().logic().unwrap();
    let signal: Ref = "#k1.logic.contact".parse().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    logic
        .changes()
        .iter()
        .find(|change| change.signal == index && change.level == Level::High)
        .map(|change| change.at.as_ps())
        .expect("the contact closes")
}

/// When the one `rating.current` warning in `diagnostics` that names `quantity` starts, its
/// peak, when it peaked and how long it is over.
fn warned(diagnostics: &[Diagnostic], quantity: &str) -> (u64, f64, u64, u64) {
    let found: Vec<Value> = diagnostics
        .iter()
        .map(|diagnostic| serde_json::to_value(diagnostic).unwrap())
        .filter(|found| found["code"] == "rating.current")
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    let warning = &found[0];
    assert_eq!(warning["refs"], serde_json::json!([quantity]), "{warning}");
    let data = &warning["data"];
    (
        warning["t_ps"].as_u64().unwrap(),
        data["peak"].as_f64().unwrap(),
        data["peak_ps"].as_u64().unwrap(),
        data["over_ps"].as_u64().unwrap(),
    )
}

/// The warning starts and peaks at the close, its peak is the restart's 5 V over 0.2 ohm, the
/// capacitor held behind its 1e-10 ohm hold, less the volts that leaked onto it through the open
/// contact, and it is over for the closed form's
/// `tau ln(25 / 0.5)`, 7.82 us, to the 1% the steps that sample it allow.
fn assert_warns_at(results: &Results, closed: u64) {
    let (at, peak, peak_at, over) = warned(results.diagnostics(), "#v1.i");
    assert_eq!(at, closed, "warns at {at} ps, closed at {closed}");
    assert_eq!(peak_at, closed, "peaks at {peak_at} ps, closed at {closed}");
    let tau = OHM * FARAD;
    let want = 5.0 / OHM;
    assert!(
        (peak - want).abs() <= 1e-4 * want,
        "{peak} A against {want} A"
    );
    let over_ps = tau * libm::log(5.0 / OHM / LIMIT) * 1e12;
    assert!(
        (over as f64 - over_ps).abs() <= 0.01 * over_ps,
        "over {over} ps against {over_ps}"
    );
}

#[test]
fn a_switch_closing_onto_a_discharged_capacitor_warns_on_its_inrush() {
    let results = simulate(&switched());
    assert_warns_at(&results, CLOSE_PS);
}

#[test]
fn a_relay_contact_closing_onto_a_discharged_capacitor_warns_on_its_inrush() {
    let results = simulate(&relayed());
    let closed = contact_closed(&results);
    assert!(closed > 9_000_000_000, "the contact closed at {closed} ps");
    assert_warns_at(&results, closed);
}

/// `json` with `c1` given no `initial` and `farad`.
fn with_no_initial(json: &str, farad: f64) -> String {
    let mut netlist: Value = serde_json::from_str(json).unwrap();
    let c1 = (netlist["parts"].as_array_mut().unwrap().iter_mut())
        .find(|part| part["name"] == "c1")
        .unwrap();
    c1["initial"] = Value::Null;
    c1["capacitance"]["value"] = farad.into();
    netlist.to_string()
}

/// An open contact's insulation would charge the capacitor in hours, and the run would start as
/// if it had, with no inrush left to find.
#[test]
fn a_capacitor_behind_an_open_contact_starts_empty_with_no_initial_set() {
    let results = simulate(&with_no_initial(&switched(), FARAD));
    assert_warns_at(&results, CLOSE_PS);
    let results = simulate(&with_no_initial(&relayed(), FARAD));
    assert_warns_at(&results, contact_closed(&results));
}

#[test]
fn a_capacitor_behind_an_open_contact_is_not_floating() {
    let results = simulate(&with_no_initial(&switched(), FARAD));
    let codes: Vec<&str> = results.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["rating.current"]);
}

/// The voltage across `c1` at the start of `parts`, with `c1` of `farad` and no `initial`, and
/// the run's warnings.
fn starts_at(nets: &str, parts: &str, farad: f64) -> (f64, Vec<Diagnostic>) {
    let results = simulate(&with_no_initial(&netlist(nets, parts), farad));
    let trace = results.trace().unwrap();
    let cap: Ref = "#net.cap".parse().unwrap();
    let column = trace.columns().iter().position(|c| *c == cap).unwrap();
    (trace.column(column)[0], results.diagnostics().to_vec())
}

fn ohms(name: &str, a: &str, b: &str, ohm: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "resistor", "pins": {{ "a": "{a}", "b": "{b}" }},
          "resistance": {{ "value": {ohm:?}, "unit": "ohm" }}, "ratings": {{ "power": null }} }}"#
    )
}

#[test]
fn a_capacitor_behind_an_off_transistor_starts_empty() {
    let nmos = |gate: &str| {
        format!(
            r#"{{ "name": "q1", "kind": "nmos",
          "pins": {{ "drain": "vcc", "gate": "{gate}", "source": "cap" }},
          "transconductance_parameter": {{ "value": 0.5, "unit": "A/V^2" }},
          "threshold_voltage": {{ "value": 2.0, "unit": "V" }},
          "channel_length_modulation": {{ "value": 0.01, "unit": "1/V" }},
          "gate_source_capacitance": {{ "value": 1e-10, "unit": "F" }},
          "gate_drain_capacitance": {{ "value": 1e-11, "unit": "F" }},
          "drain_source_capacitance": {{ "value": 1e-11, "unit": "F" }},
          "ratings": {{ "current": null, "power": null }} }}"#
        )
    };
    let (off, _) = starts_at("", &nmos("gnd"), FARAD);
    assert!(off.abs() < 1e-6, "{off} V");
    // On, it charges it to a threshold under its gate.
    let (on, _) = starts_at("", &nmos("vcc"), FARAD);
    assert!(on > 2.5, "{on} V");
}

/// The volts each of 10 uF capacitors in series starts with, from `cap` down to ground, with
/// `parts` around them. The lowest is `c1`, and the nets between them are `s1` and up.
fn in_series(count: usize, nets: &str, parts: &[String]) -> Vec<f64> {
    let mut names: Vec<String> = (1..count).map(|n| format!("s{n}")).collect();
    names.push("gnd".to_string());
    let nets: String = (names[..count - 1].iter())
        .map(|net| format!(", \"{net}\""))
        .chain([nets.to_string()])
        .collect();
    let mut json: Value = serde_json::from_str(&netlist(&nets, &parts.join(","))).unwrap();
    let all = json["parts"].as_array_mut().unwrap();
    let c1 = all.iter_mut().find(|part| part["name"] == "c1").unwrap();
    c1["initial"] = Value::Null;
    let one = c1.clone();
    c1["pins"]["a"] = names
        .get(count.wrapping_sub(2))
        .map_or("cap", |net| net)
        .into();
    let mut top = "cap";
    for (n, net) in names[..count - 1].iter().enumerate() {
        let mut more = one.clone();
        more["name"] = format!("more{n}").into();
        more["pins"] = serde_json::json!({ "a": top, "b": net });
        all.push(more);
        top = net;
    }
    let results = simulate(&json.to_string());
    let trace = results.trace().unwrap();
    let volts = |net: &str| {
        if net == "gnd" {
            return 0.0;
        }
        let net: Ref = format!("#net.{net}").parse().unwrap();
        let column = trace.columns().iter().position(|c| *c == net).unwrap();
        trace.column(column)[0]
    };
    let mut top = "cap";
    let across = names.iter().map(|net| {
        let volts = volts(top) - volts(net);
        top = net;
        volts
    });
    across.collect()
}

/// The insulation of an open contact charges the first of a row of capacitors, and once that one
/// starts empty, the next.
#[test]
fn capacitors_in_series_behind_an_open_contact_all_start_empty() {
    let open = [switch("sw1", "vcc", "cap", OHM)];
    for count in [1, 2, 3] {
        let volts = in_series(count, "", &open);
        assert!(volts.iter().all(|v| v.abs() < 1e-3), "{count}: {volts:?}");
    }
}

/// A supply charges the lower of two capacitors through a resistor, and only an open contact the
/// upper one.
#[test]
fn a_capacitor_a_supply_charges_stays_charged_beside_one_that_starts_empty() {
    let parts = [
        switch("sw1", "vcc", "cap", OHM),
        ohms("r1", "vcc", "mid", 1000.0),
        ohms("r2", "mid", "gnd", 1000.0),
        ohms("r3", "mid", "s1", 1000.0),
    ];
    let volts = in_series(2, ", \"mid\"", &parts);
    assert!(volts[0].abs() < 1e-3, "{volts:?}");
    assert!((volts[1] - 2.5).abs() < 1e-3, "{volts:?}");
}

/// A resistor charges a capacitor in earnest, up to the largest a maker uses, beside an open
/// contact or not.
#[test]
fn a_capacitor_a_resistor_charges_starts_charged() {
    let parts = [
        ohms("r1", "vcc", "cap", 10e6),
        switch("sw1", "cap", "gnd", OHM),
    ];
    let (volts, _) = starts_at("", &parts.join(","), FARAD);
    assert!(volts > 4.9, "{volts} V");
}

/// The capacitor each `capacitor.power_on_surge` names.
fn surges(found: &[Diagnostic]) -> Vec<String> {
    (found.iter())
        .filter(|d| d.code() == "capacitor.power_on_surge")
        .flat_map(|d| d.refs())
        .map(|r| r.to_string())
        .collect()
}

#[test]
fn a_large_capacitor_that_starts_charged_from_a_supply_is_not_checked_at_power_on() {
    let near = ohms("r1", "vcc", "cap", 0.5);
    let (_, found) = starts_at("", &near, 1000e-6);
    assert_eq!(surges(&found), ["#c1"]);
    let surge = found
        .iter()
        .find(|d| d.code() == "capacitor.power_on_surge");
    let json = serde_json::to_value(surge.unwrap()).unwrap();
    assert_eq!(json["t_ps"], Value::Null);
    assert_eq!(
        json["message"],
        "#c1 is 1000 uF and starts the run charged to 5 V, so the surge that charges it at power-on is not checked; give it \"initial\": \"0V\" to check it"
    );

    // At 47 uF, or behind a resistor that holds the surge down, or inside a board, or empty.
    assert_eq!(surges(&starts_at("", &near, 47e-6).1), [""; 0]);
    let far = ohms("r1", "vcc", "cap", 1000.0);
    assert_eq!(surges(&starts_at("", &far, 1000e-6).1), [""; 0]);
    let empty = netlist("", &near).replace("1e-5", "1e-3");
    assert_eq!(surges(simulate(&empty).diagnostics()), [""; 0]);
    let inside = with_no_initial(&empty, 1000e-6).replace("\"c1\"", "\"board__c1\"");
    assert_eq!(surges(simulate(&inside).diagnostics()), [""; 0]);
}

/// What holds the surge down is a resistor anywhere on the way round, before the capacitor or
/// after it.
#[test]
fn a_resistor_on_the_ground_side_of_a_large_capacitor_holds_its_surge_down() {
    for (fed, back, warns) in [
        (0.5, 0.5, true),
        (0.5, 10e3, false),
        (10e3, 0.5, false),
        // Each step counts on its own.
        (99.0, 99.0, true),
        (0.5, 100.0, false),
    ] {
        let parts = [
            ohms("r1", "vcc", "cap", fed),
            ohms("r2", "low", "gnd", back),
        ];
        let mut json: Value = serde_json::from_str(&with_no_initial(
            &netlist(", \"low\"", &parts.join(",")),
            1000e-6,
        ))
        .unwrap();
        let all = json["parts"].as_array_mut().unwrap();
        let c1 = all.iter_mut().find(|part| part["name"] == "c1").unwrap();
        c1["pins"]["b"] = "low".into();
        let found = surges(simulate(&json.to_string()).diagnostics());
        assert_eq!(found == ["#c1"], warns, "{fed} and {back} ohm: {found:?}");
    }
}

/// A capacitor from ground to a negative rail, which a source behind its own resistance holds
/// below ground, surges as one on a positive rail does.
#[test]
fn a_large_capacitor_on_a_negative_rail_warns_of_its_surge() {
    for (ohm, warns) in [(0.5, true), (1000.0, false)] {
        let source = r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "mid", "n": "neg" },
            "voltage": { "value": 9.0, "unit": "V" } }"#;
        let parts = [ohms("r1", "mid", "gnd", ohm), source.to_string()].join(",");
        let json = with_no_initial(&netlist(", \"mid\", \"neg\"", &parts), 1000e-6);
        let mut json: Value = serde_json::from_str(&json).unwrap();
        let all = json["parts"].as_array_mut().unwrap();
        let c1 = all.iter_mut().find(|part| part["name"] == "c1").unwrap();
        c1["pins"] = serde_json::json!({ "a": "gnd", "b": "neg" });
        let found = surges(simulate(&json.to_string()).diagnostics());
        assert_eq!(found == ["#c1"], warns, "{ohm} ohm: {found:?}");
    }
}

const RAIL_V: f64 = 5.0;
/// The second rail, 10 uV over the first.
const RAIL_HIGH_V: f64 = 5.00001;
const RAIL_FARAD: f64 = 10e-6;
const RAIL_OHM: f64 = 0.02;
/// Under the 0.5 mA the close draws by 0.4%, and over what the first step after it reads.
const RAIL_LIMIT: f64 = 4.98e-4;
const RAIL_CLOSE_PS: u64 = 10_000_000;
const RAIL_STOP_PS: u64 = 20_000_000;

/// Two 10 uF rails, at 5 V and 10 uV over it, each held through 1 kohm, and a switch of
/// 20 mohm between them rated `RAIL_LIMIT` peak, open until `events` close it. The close draws
/// 0.5 mA, which decays in 100 ns. That moves each capacitor 5 uV, so a first step of 1 ns
/// after the close holds their error to Newton's 1 nV floor and reads 1% under the peak.
fn rails(events: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": {RAIL_STOP_PS}, "max_step_ps": 1000000, "grid_ps": 1000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "va", "vb", "a", "b"],
      "parts": [
        {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "va", "n": "gnd" }},
          "voltage": {{ "value": {RAIL_V:?}, "unit": "V" }} }},
        {{ "name": "v2", "kind": "voltage_source", "pins": {{ "p": "vb", "n": "gnd" }},
          "voltage": {{ "value": {RAIL_HIGH_V:?}, "unit": "V" }} }},
        {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "va", "b": "a" }},
          "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
        {{ "name": "r2", "kind": "resistor", "pins": {{ "a": "vb", "b": "b" }},
          "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
        {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "a", "b": "gnd" }},
          "capacitance": {{ "value": {RAIL_FARAD:?}, "unit": "F" }}, "initial": null }},
        {{ "name": "c2", "kind": "capacitor", "pins": {{ "a": "b", "b": "gnd" }},
          "capacitance": {{ "value": {RAIL_FARAD:?}, "unit": "F" }}, "initial": null }},
        {{ "name": "sw1", "kind": "switch", "pins": {{ "a": "a", "b": "b" }},
          "on_resistance": {{ "value": {RAIL_OHM:?}, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
          "initial": "open", "events": [{events}], "bounce": null,
          "ratings": {{ "current": {{ "value": {RAIL_LIMIT:?}, "unit": "A" }}, "voltage": null }} }}
      ]
    }}"#
    )
}

/// The switch closes at `RAIL_CLOSE_PS`.
fn rails_closed() -> String {
    rails(&format!(
        r#"{{ "t_ps": {RAIL_CLOSE_PS}, "state": "closed" }}"#
    ))
}

/// The restart's current at the close, the rails' difference over the switch. The holds and
/// the 1 Gohm the open switch leaked before it move it by under 1e-5 of itself.
fn rail_peak() -> f64 {
    (RAIL_HIGH_V - RAIL_V) / RAIL_OHM
}

/// The rating warns from the close and peaks there at the restart's current, and is over for
/// the closed form's `tau ln(peak / edge)`, about 300 ps, `edge` the least current that reads
/// over the rating at 3 significant digits.
fn assert_rails_warn(diagnostics: &[Diagnostic]) {
    let (at, peak, peak_at, over) = warned(diagnostics, "#sw1.i");
    assert_eq!(at, RAIL_CLOSE_PS, "warns at {at} ps");
    assert_eq!(peak_at, RAIL_CLOSE_PS, "peaks at {peak_at} ps");
    let want = rail_peak();
    assert!(
        (peak - want).abs() <= 1e-5 * want,
        "{peak} A against {want} A"
    );
    let tau = RAIL_OHM * RAIL_FARAD / 2.0;
    let over_ps = tau * libm::log(want / 4.985e-4) * 1e12;
    assert!(
        (over as f64 - over_ps).abs() <= 0.01 * over_ps,
        "over {over} ps against {over_ps}"
    );
}

/// The peak at the close is in no step's row, so only the restart solve there reads it. Its
/// rating warns from the close, and the envelope of the interval that starts at the close
/// holds it, though the row there holds the open switch.
#[test]
fn a_peak_only_the_restart_at_an_edge_reads_warns_and_reaches_the_envelope() {
    let results = simulate(&rails_closed());
    assert_rails_warn(results.diagnostics());
    let trace = results.trace().unwrap();
    let row = trace
        .time()
        .iter()
        .position(|at| at.as_ps() == RAIL_CLOSE_PS)
        .expect("a row at the close");
    let current: Ref = "#sw1.i".parse().unwrap();
    let j = trace.columns().iter().position(|r| *r == current).unwrap();
    let want = rail_peak();
    assert!(
        trace.column(j)[row].abs() < 1e-9 * want,
        "the row at the close holds the open switch, {} A",
        trace.column(j)[row]
    );
    let held = trace.min_column(j)[row]
        .abs()
        .max(trace.max_column(j)[row].abs());
    assert!(
        (held - want).abs() <= 1e-5 * want,
        "the interval after the close holds {held} A, against {want} A"
    );
}

/// The warnings a batch run of `json` reports.
fn rail_warnings(json: &str) -> Vec<Diagnostic> {
    simulate(json)
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.severity() == Severity::Warning)
        .cloned()
        .collect()
}

/// A session advanced in calls that stop 1 ps before the close, at it, 1 ps after it and inside
/// the first step after it reads the warning one run reports. A call that stops at the close
/// already reads the peak, since its restart is solved there.
#[test]
fn calls_split_around_an_edge_read_its_restart_as_one_run_does() {
    let json = rails_closed();
    let mut session = Session::open_json(json.as_bytes(), &Blobs::new()).unwrap();
    for at in [
        RAIL_CLOSE_PS - 1,
        RAIL_CLOSE_PS,
        RAIL_CLOSE_PS + 1,
        RAIL_CLOSE_PS + 300,
        RAIL_CLOSE_PS + 1_000,
        RAIL_STOP_PS,
    ] {
        assert_ne!(session.advance_to(Time::from_ps(at)), Status::Faulted);
        if at == RAIL_CLOSE_PS {
            let (_, peak, ..) = warned(&session.diagnostics(), "#sw1.i");
            assert!((peak - rail_peak()).abs() <= 1e-5 * rail_peak(), "{peak} A");
        }
    }
    assert_eq!(session.status(), Status::Stopped);
    assert_eq!(session.diagnostics(), rail_warnings(&json));
    assert_rails_warn(&session.diagnostics());
}

/// An input that closes the switch at the close lands inside the step the session had solved
/// past it, so that step is solved again to end there. The restart there reads the peak as a
/// run with the close in its netlist does.
#[test]
fn an_input_at_an_edge_reads_its_restart_as_one_run_does() {
    let json = rails("");
    let mut session = Session::open_json(json.as_bytes(), &Blobs::new()).unwrap();
    session.advance_to(Time::from_ps(RAIL_CLOSE_PS));
    let switch = Name::new("sw1").unwrap();
    let applied = session
        .apply(&Input {
            part: switch.clone(),
            at: session.now(),
            setting: Setting::Contact(Contact::Closed),
        })
        .unwrap();
    assert_eq!(applied.at.as_ps(), RAIL_CLOSE_PS);
    session.advance_to(Time::from_ps(RAIL_STOP_PS));
    assert_eq!(session.status(), Status::Stopped);
    let mut landed = netlist::parse(json.as_bytes()).unwrap();
    let id = landed.part_id(&switch).unwrap();
    landed.append(id, applied.at, Appended::Contact(Contact::Closed));
    let batch: Vec<Diagnostic> = orbe_engine::simulate(&landed)
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.severity() == Severity::Warning)
        .cloned()
        .collect();
    assert_eq!(session.diagnostics(), batch);
    assert_eq!(batch, rail_warnings(&rails_closed()));
    assert_rails_warn(&session.diagnostics());
}

/// A source stepping from 0 V to 5 V at `RAIL_CLOSE_PS` across 10 uF and 1 kohm to ground,
/// rated 0.5 A peak, with `series` among its fields.
fn stepped(series: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": {RAIL_STOP_PS}, "max_step_ps": 1000000, "grid_ps": 1000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "vcc"],
      "parts": [
        {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},{series}
          "voltage": {{ "kind": "steps", "initial": {{ "value": 0.0, "unit": "V" }},
            "events": [{{ "t_ps": {RAIL_CLOSE_PS}, "level": {{ "value": 5.0, "unit": "V" }} }}] }},
          "ratings": {{ "current": {{ "value": {LIMIT:?}, "unit": "A", "basis": "peak" }} }} }},
        {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "vcc", "b": "gnd" }},
          "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
        {{ "name": "c1", "kind": "capacitor", "pins": {{ "a": "vcc", "b": "gnd" }},
          "capacitance": {{ "value": {RAIL_FARAD:?}, "unit": "F" }}, "initial": null }}
      ]
    }}"#
    )
}

/// The largest magnitude of `quantity` in the interval that starts at `RAIL_CLOSE_PS`.
fn held_after_the_jump(results: &Results, quantity: &str) -> f64 {
    let trace = results.trace().unwrap();
    let row = trace
        .time()
        .iter()
        .position(|at| at.as_ps() == RAIL_CLOSE_PS)
        .expect("a row at the jump");
    let reference: Ref = quantity.parse().unwrap();
    let j = trace
        .columns()
        .iter()
        .position(|r| *r == reference)
        .unwrap();
    trace.min_column(j)[row]
        .abs()
        .max(trace.max_column(j)[row].abs())
}

/// An ideal source that jumps across a capacitor moves its voltage at once. The restart's hold
/// carries that charge in 1 fs, 5e10 A here, which no part carries, so it neither warns nor
/// reaches the envelope. The steps after the jump read the 5 mA the resistor draws.
#[test]
fn an_ideal_source_jumping_across_a_capacitor_leaves_the_restart_unsampled() {
    let results = simulate(&stepped(""));
    assert!(
        results
            .diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.severity() != Severity::Warning),
        "{:?}",
        results.diagnostics()
    );
    for quantity in ["#v1.i", "#c1.i"] {
        let held = held_after_the_jump(&results, quantity);
        assert!(held < 0.01, "{quantity} holds {held} A after the jump");
    }
}

/// Behind 1 ohm the same jump draws 5 A into the capacitor, a current the source carries, so
/// the restart reads it and the rating warns from the jump.
#[test]
fn a_source_with_series_resistance_jumping_across_a_capacitor_warns_at_the_jump() {
    let results = simulate(&stepped(
        r#" "series_resistance": { "value": 1.0, "unit": "ohm" },"#,
    ));
    let (at, peak, peak_at, _) = warned(results.diagnostics(), "#v1.i");
    assert_eq!((at, peak_at), (RAIL_CLOSE_PS, RAIL_CLOSE_PS));
    assert!((peak - 5.0).abs() <= 1e-6 * 5.0, "{peak} A against 5 A");
    let held = held_after_the_jump(&results, "#v1.i");
    assert!((held - 5.0).abs() <= 1e-6 * 5.0, "{held} A against 5 A");
}
