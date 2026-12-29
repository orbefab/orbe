//! A `cst816` touch schedule: each point is after t = 0, at least 2000 ps after the previous
//! one, and each coordinate is from 0 to 4095. A `cst9217`'s is on its glass of 466 by 466.

use orbe_engine::netlist::{self};

use orbe_engine::diagnostic::{Diagnostic, ScheduleRule, ValueRule};

fn chip(touches: &str) -> String {
    format!(
        r#"{{
      "version": 1,
      "seed": 0,
      "analysis": {{ "transient": {{ "stop_ps": 1000000000, "max_step_ps": 1000000, "grid_ps": 1000000 }} }},
      "ground": "gnd",
      "nets": ["gnd", "vcc", "scl", "sda", "int", "rst"],
      "parts": [{{
        "name": "u2",
        "kind": "cst816",
        "pins": {{ "VCC": "vcc", "GND": "gnd", "SCL": "scl", "SDA": "sda", "INT": "int", "RST": "rst" }},
        "low_drop": {{ "value": 0.0, "unit": "V" }},
        "low_resistance": {{ "value": 133.3, "unit": "ohm" }},
        "input_threshold": {{
          "low": {{ "value": 0.3, "unit": "1" }},
          "high": {{ "value": 0.7, "unit": "1" }}
        }},
        "touches": {touches}
      }}]
    }}"#
    )
}

fn rejected(touches: &str) -> Vec<Diagnostic> {
    netlist::parse(chip(touches).as_bytes()).unwrap_err()
}

#[test]
fn a_touch_at_t_0_is_at_zero() {
    let err = rejected(r#"[{ "t_ps": 0, "x": 1, "y": 2, "down": true }]"#);
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistSchedule {
            field,
            event: 0,
            rule: ScheduleRule::AtZero,
            ..
        } if *field == "touches"
    )));
}

#[test]
fn a_touch_within_2000_ps_is_too_close() {
    let err = rejected(
        r#"[{ "t_ps": 2000, "x": 1, "y": 2, "down": true }, { "t_ps": 3000, "x": 3, "y": 4, "down": false }]"#,
    );
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistSchedule {
            field,
            event: 1,
            rule: ScheduleRule::TooClose,
            ..
        } if *field == "touches"
    )));
}

#[test]
fn a_coordinate_past_4095_is_span() {
    let err = rejected(r#"[{ "t_ps": 2000, "x": 4096, "y": 0, "down": true }]"#);
    assert!(err.iter().any(|d| matches!(
        d,
        Diagnostic::NetlistValue {
            field,
            rule: ValueRule::Span { max: 4095 },
            ..
        } if field == "touches[0].x"
    )));
}

#[test]
fn a_touch_off_a_cst9217_s_glass_is_span() {
    let on = |x: u16, y: u16| {
        let touches = format!(r#"[{{ "t_ps": 2000, "x": {x}, "y": {y}, "down": true }}]"#);
        netlist::parse(chip(&touches).replace("cst816", "cst9217").as_bytes())
    };
    assert!(on(465, 465).is_ok());
    for (x, y, field) in [(466, 0, "x"), (0, 466, "y")] {
        let found = on(x, y).unwrap_err();
        let said: Vec<_> = (found.iter())
            .map(|found| serde_json::to_value(found).unwrap()["message"].clone())
            .collect();
        let want = format!("#u2 touches[0].{field} is 466.0; it must be from 0 to 465");
        assert_eq!(said, [want]);
    }
}
