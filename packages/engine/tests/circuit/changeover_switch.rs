//! A changeover switch against two `switch` parts that open and close at the same times, and a
//! position a session sets against the same move in the netlist.

use orbe_engine::diagnostic::ValueRule;
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Model};
use orbe_engine::{Input, Rejected, Session, Setting, simulate};
use orbe_model::Time;

const MS: u64 = 1_000_000_000;

/// 5 V on `a`, ground on `b` and 1 kohm from `com` to 2 V, for 20 ms.
fn circuit(parts: &str) -> String {
    format!(
        r#"{{ "version": 1, "seed": 3, "ground": "gnd", "nets": ["gnd", "vcc", "mid", "com"],
          "analysis": {{ "transient": {{ "stop_ps": {}, "max_step_ps": {MS}, "grid_ps": 100000000 }} }},
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }}, "voltage": {{ "value": 5.0, "unit": "V" }} }},
            {{ "name": "v2", "kind": "voltage_source", "pins": {{ "p": "mid", "n": "gnd" }}, "voltage": {{ "value": 2.0, "unit": "V" }} }},
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "com", "b": "mid" }}, "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {parts} ] }}"#,
        20 * MS
    )
}

const OHMS: &str = r#""on_resistance": { "value": 0.03, "unit": "ohm" }, "off_resistance": { "value": 1e8, "unit": "ohm" }"#;

/// `sw1` with `position`, open for 1 ms in a move, with `more` fields.
fn changeover(position: &str, more: &str) -> String {
    circuit(&format!(
        r#"{{ "name": "sw1", "kind": "changeover_switch", "pins": {{ "a": "vcc", "com": "com", "b": "gnd" }}, {OHMS},
          "position": {position}, "open_time": {{ "value": {MS}, "unit": "ps" }}, {more} }}"#
    ))
}

fn at(position: f64) -> String {
    format!(r#"{{ "value": {position:?}, "unit": "1" }}"#)
}

/// Leg 1, then 3 at 5 ms and 1 at 12 ms.
fn moves() -> String {
    let event = |ms: u64, to: f64| format!(r#"{{ "t_ps": {}, "level": {} }}"#, ms * MS, at(to));
    format!(
        r#"{{ "kind": "steps", "initial": {}, "events": [{}, {}] }}"#,
        at(1.0),
        event(5, 3.0),
        event(12, 1.0)
    )
}

const BOUNCE: &str = r#""bounce": { "window": { "value": 2000000000, "unit": "ps" }, "max_bounces": { "value": 2, "unit": "1" } }"#;

fn column(json: &str, name: &str) -> Vec<f64> {
    let results = simulate(&netlist::parse(json.as_bytes()).unwrap());
    let trace = results.trace().unwrap();
    let name: Ref = name.parse().unwrap();
    let k = trace.columns().iter().position(|c| *c == name).unwrap();
    trace.column(k).to_vec()
}

#[test]
fn it_reads_as_two_switches_that_never_close_together() {
    let two = |name: &str, end: &str, initial: &str, events: [(u64, &str); 2]| {
        let events =
            events.map(|(ms, state)| format!(r#"{{ "t_ps": {}, "state": "{state}" }}"#, ms * MS));
        format!(
            r#"{{ "name": "{name}", "kind": "switch", "pins": {{ "a": "com", "b": "{end}" }}, {OHMS}, "initial": "{initial}", "events": [{}], "bounce": null }}"#,
            events.join(", ")
        )
    };
    let pair = circuit(&format!(
        "{}, {}",
        two("s1", "vcc", "closed", [(5, "open"), (13, "closed")]),
        two("s3", "gnd", "open", [(6, "closed"), (12, "open")]),
    ));
    let one = changeover(&moves(), r#""bounce": null"#);
    let com = column(&one, "#net.com");
    assert_eq!(com, column(&pair, "#net.com"));
    let near = |ms: usize, volts: f64| (com[10 * ms + 5] - volts).abs() < 1e-3;
    assert!(near(2, 5.0) && near(5, 2.0) && near(8, 0.0) && near(12, 2.0) && near(15, 5.0));
    let [s1, s3] = ["#s1.i", "#s3.i"].map(|name| column(&pair, name));
    for (i, (a, b)) in column(&one, "#sw1.i").iter().zip(s1.iter().zip(s3)) {
        assert!((i - (a + b)).abs() < 1e-9);
    }
}

/// A supply on one end and ground on the other are never joined, bounce or not.
#[test]
fn the_ends_never_meet() {
    let json = changeover(&moves(), BOUNCE);
    let parsed = netlist::parse(json.as_bytes()).unwrap();
    let Some((_, part)) = parsed.parts().find(|(_, p)| p.name.as_str() == "sw1") else {
        panic!("sw1")
    };
    let Model::ChangeoverSwitch(switch) = &part.model else {
        panic!("sw1 is a changeover switch")
    };
    let events = switch.joined.events();
    assert!(events.len() > 4, "{events:?}");
    assert!(
        events
            .windows(2)
            .all(|two| two[0].to.is_none() != two[1].to.is_none())
    );
    let first = |ms: u64| {
        events
            .iter()
            .filter(|e| e.at.as_ps() >= ms * MS)
            .map(|e| (e.at.as_ps(), e.to))
            .take(2)
            .collect::<Vec<_>>()
    };
    assert_eq!(first(5), [(5 * MS, None), (6 * MS, Some(2))]);
    assert_eq!(first(12), [(12 * MS, None), (13 * MS, Some(0))]);
    let most = column(&json, "#v1.i")
        .iter()
        .fold(0.0_f64, |most, i| most.max(i.abs()));
    assert!(most < 0.004, "{most}");
}

#[test]
fn a_position_a_session_sets_runs_as_the_netlists_own() {
    let mut session =
        Session::open(netlist::parse(changeover(&at(1.0), BOUNCE).as_bytes()).unwrap()).unwrap();
    let sw1 = Name::new("sw1").unwrap();
    let set = |ps: u64, to: f64| Input {
        part: sw1.clone(),
        at: Time::from_ps(ps),
        setting: Setting::Level {
            field: "position".to_string(),
            value: Finite::new(to).unwrap(),
        },
    };
    for wrong in [0.0, 2.0, 1.5] {
        assert_eq!(
            session.apply(&set(5 * MS, wrong)),
            Err(Rejected::Value(ValueRule::Position))
        );
    }
    assert_eq!(session.apply(&set(5 * MS, 1.0)), Err(Rejected::NoChange));
    session.advance_to(Time::from_ps(5 * MS));
    let landed = session.apply(&set(5 * MS, 3.0)).unwrap().at;
    // The next move waits until the contact of the last one is still.
    let next = session.apply(&set(5 * MS, 1.0)).unwrap().at;
    assert!(next.as_ps() > landed.as_ps() + 3 * MS, "{next:?}");
    let steps = format!(
        r#"{{ "kind": "steps", "initial": {}, "events": [{{ "t_ps": {}, "level": {} }}, {{ "t_ps": {}, "level": {} }}] }}"#,
        at(1.0),
        landed.as_ps(),
        at(3.0),
        next.as_ps(),
        at(1.0)
    );
    let batch = netlist::parse(changeover(&steps, BOUNCE).as_bytes()).unwrap();
    let results = simulate(&batch);
    let trace = results.trace().unwrap();
    let com: Ref = "#net.com".parse().unwrap();
    let k = trace.columns().iter().position(|c| *c == com).unwrap();
    for (row, at) in trace.time().iter().enumerate() {
        if *at <= session.now() {
            continue;
        }
        session.advance_to(*at);
        let volts = session.probe().unwrap().get(&com).unwrap().get();
        assert_eq!(volts, trace.column(k)[row], "{at:?}");
    }
}

#[test]
fn its_ratings_bound_the_closed_contact_and_the_open_one() {
    let warnings = |ratings: &str| {
        let more = format!(r#""bounce": null, "ratings": {ratings}"#);
        simulate(&netlist::parse(changeover(&at(1.0), &more).as_bytes()).unwrap())
            .diagnostics()
            .iter()
            .map(|d| {
                format!(
                    "{} {}",
                    d.code(),
                    serde_json::to_value(d).unwrap()["refs"][0]
                )
            })
            .collect::<Vec<_>>()
    };
    let rated = |amps: &str, volts: &str| {
        warnings(&format!(
            r#"{{ "current": {{ "value": {amps}, "unit": "A" }}, "voltage": {{ "value": {volts}, "unit": "V" }} }}"#
        ))
    };
    assert_eq!(rated("0.0031", "5.1"), [] as [&str; 0]);
    assert_eq!(rated("0.0029", "5.1"), [r##"rating.current "#sw1.i""##]);
    assert_eq!(rated("0.0031", "4.9"), [r##"rating.voltage "#sw1.pin.b""##]);
}

#[test]
fn a_field_that_breaks_a_rule_is_named() {
    let refused = |json: String| {
        let found = netlist::parse(json.as_bytes()).unwrap_err();
        let d = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        [&d["code"], &d["data"]["field"], &d["data"]["rule"]]
            .map(|v| v.as_str().unwrap_or("").to_string())
    };
    let bare = r#""bounce": null"#;
    assert_eq!(
        refused(changeover(&at(2.0), bare)),
        ["netlist.value", "position", "position"]
    );
    assert_eq!(
        refused(changeover(&moves().replacen("3.0", "2.0", 1), bare)),
        ["netlist.value", "position.events[0].level", "position"]
    );
    // 1 ms open and a 2 ms bounce leave no room for a move 3 ms after the last.
    let soon = moves().replace("12000000000", "8000000000");
    let found = netlist::parse(changeover(&soon, BOUNCE).as_bytes()).unwrap_err();
    let doc = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(doc["code"], "netlist.schedule");
    let message = doc["message"].as_str().unwrap();
    assert!(message.contains("position.events"), "{message}");
    let short = changeover(&at(1.0), bare).replace(
        &format!(r#""open_time": {{ "value": {MS}"#),
        r#""open_time": { "value": 0"#,
    );
    assert_eq!(refused(short), ["netlist.value", "open_time", "positive"]);
}
