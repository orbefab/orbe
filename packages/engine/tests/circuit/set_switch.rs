//! A `switch` with `closed`, a contact a session sets, against the same contact pressed.

use orbe_engine::diagnostic::{Bounds, ValueRule};
use orbe_engine::finite::Finite;
use orbe_engine::name::{Name, Ref};
use orbe_engine::netlist::{self, Contact};
use orbe_engine::{Input, Rejected, Session, Setting};
use orbe_model::Time;

const MS: u64 = 1_000_000_000;

/// 5 V through 10 kohm to `out`, with `s1` from there to ground.
fn circuit(contact: &str) -> String {
    format!(
        r#"{{ "version": 1, "seed": 3, "ground": "gnd", "nets": ["gnd", "vcc", "out"],
          "analysis": {{ "transient": {{ "stop_ps": {}, "max_step_ps": {MS}, "grid_ps": 100000000 }} }},
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }}, "voltage": {{ "value": 5.0, "unit": "V" }} }},
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "vcc", "b": "out" }}, "resistance": {{ "value": 10000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "s1", "kind": "switch", "pins": {{ "a": "out", "b": "gnd" }}, {contact},
              "on_resistance": {{ "value": 10.0, "unit": "ohm" }}, "off_resistance": {{ "value": 1e7, "unit": "ohm" }},
              "bounce": {{ "window": {{ "value": {MS}, "unit": "ps" }}, "max_bounces": {{ "value": 2, "unit": "1" }} }} }} ] }}"#,
        20 * MS
    )
}

fn closed(level: f64) -> String {
    circuit(&format!(
        r#""closed": {{ "value": {level:?}, "unit": "1" }}"#
    ))
}

fn open(json: &str) -> Session {
    Session::open(netlist::parse(json.as_bytes()).unwrap()).unwrap()
}

fn input(ps: u64, setting: Setting) -> Input {
    Input {
        part: Name::new("s1").unwrap(),
        at: Time::from_ps(ps),
        setting,
    }
}

fn level(to: f64) -> Setting {
    Setting::Level {
        field: "closed".to_string(),
        value: Finite::new(to).unwrap(),
    }
}

fn out(session: &Session) -> f64 {
    let net: Ref = "#net.out".parse().unwrap();
    session.probe().unwrap().get(&net).unwrap().get()
}

#[test]
fn a_contact_a_session_sets_runs_as_a_pressed_one() {
    let mut set = open(&closed(0.0));
    let mut pressed = open(&circuit(r#""initial": "open", "events": []"#));
    for (at, to) in [(5, 1.0), (12, 0.0)] {
        for session in [&mut set, &mut pressed] {
            session.advance_to(Time::from_ps(at * MS));
        }
        let contact = if to == 1.0 {
            Contact::Closed
        } else {
            Contact::Open
        };
        let landed = set.apply(&input(at * MS, level(to))).unwrap().at;
        let by_hand = pressed.apply(&input(at * MS, Setting::Contact(contact)));
        assert_eq!(landed, by_hand.unwrap().at);
        // Through the bounce and after it.
        for tenth in 1..=20 {
            let now = Time::from_ps(at * MS + tenth * MS / 10);
            set.advance_to(now);
            pressed.advance_to(now);
            assert_eq!(out(&set), out(&pressed), "{now:?}");
        }
        let want = if to == 1.0 { 0.005 } else { 4.995 };
        assert!((out(&set) - want).abs() < 1e-3, "{}", out(&set));
    }
}

#[test]
fn a_contact_a_session_sets_starts_where_the_netlist_says() {
    assert!(out(&open(&closed(1.0))) < 0.01);
    assert!(out(&open(&closed(0.0))) > 4.99);
}

#[test]
fn each_switch_takes_only_its_own_setting() {
    let mut set = open(&closed(0.0));
    let press = input(MS, Setting::Contact(Contact::Closed));
    assert_eq!(set.apply(&press), Err(Rejected::WrongSetting));
    assert_eq!(set.apply(&input(MS, level(0.0))), Err(Rejected::NoChange));
    assert_eq!(
        set.apply(&input(MS, level(0.5))),
        Err(Rejected::Value(ValueRule::Range(Bounds::Bool)))
    );
    let mut pressed = open(&circuit(r#""initial": "open", "events": []"#));
    assert_eq!(
        pressed.apply(&input(MS, level(1.0))),
        Err(Rejected::WrongSetting)
    );
}

#[test]
fn a_contact_a_session_sets_has_no_schedule_of_its_own() {
    let said = |contact: &str| {
        let found = netlist::parse(circuit(contact).as_bytes()).unwrap_err();
        found.iter().map(|d| format!("{d:?}")).collect::<String>()
    };
    let one = r#""closed": { "value": 1, "unit": "1" }"#;
    assert!(said(&format!(r#"{one}, "initial": "open""#)).contains("no `initial` or `events`"));
    assert!(said(r#""events": []"#).contains("missing field `initial`"));
    assert!(said(r#""initial": "open""#).contains("missing field `events`"));
    assert!(said(r#""closed": { "value": 2, "unit": "1" }"#).contains("closed"));
}
