use orbe_model::Time;

use orbe_engine::netlist::{self, Contact, Model};

use crate::common;

use common::{errors, with_parts};

fn switch(events: &str, bounce: &str) -> String {
    with_parts(
        r#"{ "op": {} }"#,
        &format!(
            r#"{{
          "name": "sw1",
          "kind": "switch",
          "pins": {{ "a": "a", "b": "gnd" }},
          "on_resistance": {{ "value": 0.1, "unit": "ohm" }},
          "off_resistance": {{ "value": 1e9, "unit": "ohm" }},
          "initial": "open",
          "events": {events},
          "bounce": {bounce}
        }}"#
        ),
    )
}

fn bounce(window: &str, max_bounces: &str) -> String {
    format!(
        r#"{{
          "window": {{ "value": {window}, "unit": "ps" }},
          "max_bounces": {{ "value": {max_bounces}, "unit": "1" }}
        }}"#
    )
}

#[test]
fn each_broken_event_names_its_index_and_rule() {
    let cases = [
        (
            r#"[{ "t_ps": 0, "state": "closed" }]"#,
            "null",
            "at_zero",
            0,
        ),
        (
            r#"[{ "t_ps": 5, "state": "open" }]"#,
            "null",
            "same_state",
            0,
        ),
        (
            r#"[{ "t_ps": 5000, "state": "closed" }, { "t_ps": 6999, "state": "open" }]"#,
            "null",
            "too_close",
            1,
        ),
        (
            r#"[{ "t_ps": 9000, "state": "closed" }, { "t_ps": 5000, "state": "open" }]"#,
            "null",
            "not_increasing",
            1,
        ),
        (
            r#"[{ "t_ps": 5000, "state": "closed" }, { "t_ps": 5000, "state": "open" }]"#,
            "null",
            "not_increasing",
            1,
        ),
        (
            r#"[{ "t_ps": 5000, "state": "closed" }, { "t_ps": 10999, "state": "open" }]"#,
            r#"{ "window": { "value": 4000, "unit": "ps" },
                 "max_bounces": { "value": 1, "unit": "1" } }"#,
            "too_close",
            1,
        ),
        (
            r#"[{ "t_ps": 18446744073709550000, "state": "closed" }]"#,
            r#"{ "window": { "value": 4000, "unit": "ps" },
                 "max_bounces": { "value": 1, "unit": "1" } }"#,
            "overflow",
            0,
        ),
        (
            r#"[{ "t_ps": 18446744073709550000, "state": "closed" }, { "t_ps": 18446744073709551000, "state": "open" }]"#,
            r#"{ "window": { "value": 4000, "unit": "ps" },
                 "max_bounces": { "value": 1, "unit": "1" } }"#,
            "overflow",
            0,
        ),
        (
            r#"[{ "t_ps": 18446744073709550115, "state": "closed" }, { "t_ps": 18446744073709551115, "state": "open" }]"#,
            "null",
            "too_close",
            1,
        ),
        (
            r#"[{ "t_ps": 18446744073709545616, "state": "closed" }, { "t_ps": 18446744073709545716, "state": "open" }]"#,
            r#"{ "window": { "value": 4000, "unit": "ps" },
                 "max_bounces": { "value": 1, "unit": "1" } }"#,
            "too_close",
            1,
        ),
        (
            r#"[{ "t_ps": 10000, "state": "closed" }, { "t_ps": 10001, "state": "open" }]"#,
            r#"{ "window": { "value": 18446744073709540615, "unit": "ps" },
                 "max_bounces": { "value": 8, "unit": "1" } }"#,
            "too_close",
            1,
        ),
    ];
    for (events, bounce, rule, event) in cases {
        assert_eq!(
            errors(&switch(events, bounce)),
            [format!(
                r##""netlist.schedule" ["#sw1"] {{"event":{event},"rule":"{rule}"}}"##
            )],
            "{events}"
        );
    }
    let spaced = r#"[{ "t_ps": 5000, "state": "closed" }, { "t_ps": 7000, "state": "open" }]"#;
    assert!(netlist::parse(switch(spaced, "null").as_bytes()).is_ok());
    let after_window =
        r#"[{ "t_ps": 5000, "state": "closed" }, { "t_ps": 11000, "state": "open" }]"#;
    assert!(netlist::parse(switch(after_window, &bounce("4000", "1")).as_bytes()).is_ok());
    let gap_fits_at_the_top = r#"[{ "t_ps": 18446744073709549615, "state": "closed" }, { "t_ps": 18446744073709551615, "state": "open" }]"#;
    assert!(netlist::parse(switch(gap_fits_at_the_top, "null").as_bytes()).is_ok());
}

#[test]
fn bounce_values_follow_the_value_rules() {
    let events = r#"[{ "t_ps": 5000, "state": "closed" }]"#;
    assert_eq!(
        errors(&switch(events, &bounce("0", "1"))),
        [r##""netlist.value" ["#sw1"] {"field":"bounce.window","rule":"positive","value":0.0}"##]
    );
    assert_eq!(
        errors(&switch(events, &bounce("4000", "0"))),
        [
            r##""netlist.value" ["#sw1"] {"field":"bounce.max_bounces","rule":"positive","value":0.0}"##
        ]
    );
    assert_eq!(
        errors(&switch(events, &bounce("7999", "2"))),
        [
            r##""netlist.value" ["#sw1"] {"field":"bounce.window","rule":"bounce_room","value":7999.0}"##
        ]
    );
    assert!(netlist::parse(switch(events, &bounce("8000", "2")).as_bytes()).is_ok());
    let unit = switch(events, &bounce("4000", "1")).replace(r#""unit": "ps""#, r#""unit": "s""#);
    assert_eq!(
        errors(&unit),
        [r##""netlist.unit" ["#sw1"] {"expected":"ps","field":"bounce.window","found":"s"}"##]
    );
    for (window, max_bounces) in [
        ("4000.0", "1"),
        ("1e9", "1"),
        ("4000", "256"),
        ("4000", "-1"),
    ] {
        let err =
            netlist::parse(switch(events, &bounce(window, max_bounces)).as_bytes()).unwrap_err();
        assert_eq!(err[0].code(), "netlist.syntax", "{window} {max_bounces}");
    }
    let missing = switch(events, "null").replace(",\n          \"bounce\": null", "");
    assert!(!missing.contains("bounce"), "{missing}");
    let err = netlist::parse(missing.as_bytes()).unwrap_err();
    let text = serde_json::to_string(&err[0]).unwrap();
    assert!(text.contains("missing field `bounce`"), "{text}");
}

fn only_switch(netlist: &netlist::Netlist) -> &orbe_engine::passive::Switch {
    let Model::Switch(switch) = &netlist.parts().next().unwrap().1.model else {
        panic!("not a switch");
    };
    switch
}

/// Each appended event draws the bounce parse draws for an event at its index, so the
/// netlist equals the parse of a document that lists every event.
#[test]
fn an_appended_event_bounces_as_parse_bounces_it() {
    let event = |t_ps: u64, state: &str| format!(r#"{{ "t_ps": {t_ps}, "state": "{state}" }}"#);
    let document =
        |events: &[String]| switch(&format!("[{}]", events.join(", ")), &bounce("1000000", "4"));
    let mut appended =
        netlist::parse(document(&[event(2_000_000_000, "closed")]).as_bytes()).unwrap();
    let mut events = vec![event(2_000_000_000, "closed")];
    for (k, to) in [Contact::Open, Contact::Closed, Contact::Open]
        .into_iter()
        .enumerate()
    {
        let from = Time::from_ps(5_000_000_000 * (k as u64 + 1));
        let at = only_switch(&appended).earliest(from).unwrap();
        let id = appended.parts().next().unwrap().0;
        appended.append(id, at, netlist::Appended::Contact(to));
        let state = if to == Contact::Open {
            "open"
        } else {
            "closed"
        };
        events.push(event(at.as_ps(), state));
        let parsed = netlist::parse(document(&events).as_bytes()).unwrap();
        assert!(only_switch(&parsed).schedule.events().len() > 2 * events.len());
        assert_eq!(
            only_switch(&appended),
            only_switch(&parsed),
            "event {}",
            k + 1
        );
    }
}
