use orbe_engine::netlist::{self};

use std::fs;
use std::path::PathBuf;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/netlist/fixtures/invalid")
        .join(name);
    fs::read(path).unwrap()
}

#[test]
fn one_fixture_per_netlist_code() {
    let cases = [
        ("netlist.syntax.json", "netlist.syntax", &[][..]),
        ("netlist.version.json", "netlist.version", &[]),
        ("netlist.name.json", "netlist.name", &[]),
        ("netlist.duplicate.json", "netlist.duplicate", &["#r1"]),
        (
            "netlist.unknown_net.json",
            "netlist.unknown_net",
            &["#r2.pin.b"],
        ),
        ("netlist.pins.json", "netlist.pins", &["#r1"]),
        ("netlist.unit.json", "netlist.unit", &["#r1"]),
        ("netlist.value.json", "netlist.value", &["#r1"]),
        ("netlist.ground.json", "netlist.ground", &[]),
    ];
    for (file, code, refs) in cases {
        let err = netlist::parse(&fixture(file)).unwrap_err();
        assert_eq!(err.len(), 1, "{file}: {err:?}");
        assert_eq!(err[0].code(), code, "{file}");
        let got: Vec<String> = err[0].refs().iter().map(ToString::to_string).collect();
        assert_eq!(got, refs, "{file}");
    }
}

#[test]
fn duplicate_net_refs_the_net() {
    let json = br#"{
      "version": 1,
      "seed": 1,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["gnd", "vin", "vin"],
      "parts": []
    }"#;
    let err = netlist::parse(json).unwrap_err();
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].code(), "netlist.duplicate");
    assert_eq!(err[0].refs(), vec!["#net.vin".parse().unwrap()]);
}

#[test]
fn future_version_wins_over_a_schema_error() {
    let err = netlist::parse(br#"{"version": 2, "nope": true}"#).unwrap_err();
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].code(), "netlist.version");
    assert!(err[0].refs().is_empty());
    let wire = serde_json::to_value(&err[0]).unwrap();
    assert_eq!(
        wire["data"],
        serde_json::json!({"found": 2, "supported": [1]})
    );
    assert_eq!(
        wire["message"],
        "netlist version 2 is not supported; this engine reads 1"
    );
}

/// Version 1 gives a value no `source`, and an unknown field is an error.
#[test]
fn a_value_with_a_source_is_syntax() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/circuits/divider/netlist.json");
    let divider = fs::read_to_string(path).unwrap();
    let sourced = divider.replacen(r#""unit": "V""#, r#""unit": "V", "source": "user""#, 1);
    assert_ne!(sourced, divider);
    let err = netlist::parse(sourced.as_bytes()).unwrap_err();
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].code(), "netlist.syntax");
}

#[test]
fn reordering_parts_and_nets_keeps_the_same_ids() {
    let shuffled = br#"{
      "version": 1,
      "seed": 0,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["vout", "vin", "gnd"],
      "parts": [
        {
          "name": "r2",
          "kind": "resistor",
          "pins": { "b": "gnd", "a": "vout" },
          "resistance": { "value": 2000.0, "unit": "ohm" },
          "ratings": { "power": null }
        },
        {
          "name": "v1",
          "kind": "voltage_source",
          "pins": { "n": "gnd", "p": "vin" },
          "voltage": { "value": 5.0, "unit": "V" }
        },
        {
          "name": "r1",
          "kind": "resistor",
          "pins": { "b": "vout", "a": "vin" },
          "resistance": {
            "value": 1000.0,
            "unit": "ohm"
          },
          "ratings": { "power": null }
        }
      ]
    }"#;
    let netlist = netlist::parse(shuffled).unwrap();
    let nets: Vec<_> = netlist
        .nets()
        .map(|(_, n)| n.as_str().to_string())
        .collect();
    assert_eq!(nets, ["gnd", "vin", "vout"]);
    let parts: Vec<_> = netlist
        .parts()
        .map(|(_, p)| p.name.as_str().to_string())
        .collect();
    assert_eq!(parts, ["r1", "r2", "v1"]);

    let pin_nets = |part: &str| -> Vec<String> {
        let (_, found) = netlist
            .parts()
            .find(|(_, p)| p.name.as_str() == part)
            .unwrap();
        found
            .model
            .pins()
            .iter()
            .map(|id| netlist.net_name(*id).as_str().to_string())
            .collect()
    };
    assert_eq!(pin_nets("r1"), ["vin", "vout"]);
    assert_eq!(pin_nets("r2"), ["vout", "gnd"]);
    assert_eq!(pin_nets("v1"), ["vin", "gnd"]);
    assert_eq!(
        netlist
            .part(netlist.parts().next().unwrap().0)
            .name
            .as_str(),
        "r1"
    );
}

#[test]
fn duplicate_pin_key_is_syntax() {
    let json = br#"{
      "version": 1,
      "seed": 0,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["gnd", "vin", "vout"],
      "parts": [
        {
          "name": "r1",
          "kind": "resistor",
          "pins": { "a": "vout", "b": "gnd", "b": "vin" },
          "resistance": { "value": 1000.0, "unit": "ohm" },
          "ratings": { "power": null }
        }
      ]
    }"#;
    let err = netlist::parse(json).unwrap_err();
    assert_eq!(err.len(), 1, "{err:?}");
    assert_eq!(err[0].code(), "netlist.syntax");
    let text = serde_json::to_string(&err[0]).unwrap();
    assert!(text.contains("duplicate pin `b`"), "{text}");
    assert!(text.contains("\"path\":\"parts[0]\""), "{text}");
}

#[test]
fn trailing_bytes_are_syntax_and_whitespace_is_kept() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/circuits/divider/netlist.json");
    let bytes = fs::read(path).unwrap();
    let mut spaced = bytes.clone();
    spaced.extend(b"\n  \n");
    assert!(netlist::parse(&spaced).is_ok());

    let mut trailed = bytes;
    trailed.extend(b"\nthis is not json");
    let err = netlist::parse(&trailed).unwrap_err();
    assert_eq!(err.len(), 1, "{err:?}");
    assert_eq!(err[0].code(), "netlist.syntax");
}

#[test]
fn future_version_wins_over_trailing_bytes() {
    let err = netlist::parse(br#"{"version": 2} this is not json"#).unwrap_err();
    assert_eq!(err.len(), 1);
    assert_eq!(err[0].code(), "netlist.version");
}

/// A net `open` lists gets no `net.floating`, another floating net still does, and a name
/// `open` gives that is not a net is `netlist.unknown_net`.
#[test]
fn open_nets_do_not_float() {
    let text = |open: &str| {
        format!(
            r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "op": {{}} }},
          "ground": "gnd",
          "nets": ["gnd", "a", "b", "c"],
          "open": {open},
          "parts": [
            {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "a", "b": "b" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
            {{ "name": "r2", "kind": "resistor", "pins": {{ "a": "c", "b": "gnd" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }}
          ]
        }}"#
        )
    };
    let floating = |open: &str| -> Vec<String> {
        let netlist = netlist::parse(text(open).as_bytes()).unwrap();
        orbe_engine::floating_nets(&netlist)
            .iter()
            .map(|d| d.refs()[0].to_string())
            .collect()
    };
    assert_eq!(floating("[]"), ["#net.a", "#net.b"]);
    assert_eq!(floating(r#"["a"]"#), ["#net.b"]);
    let refused = netlist::parse(text(r#"["nowhere"]"#).as_bytes()).unwrap_err();
    assert_eq!(refused[0].code(), "netlist.unknown_net");
}

/// A name `scene_pins` gives that is not a net is `netlist.unknown_net`.
#[test]
fn scene_pins_name_nets() {
    let text = |pins: &str| {
        format!(
            r#"{{ "version": 1, "seed": 0, "analysis": {{ "op": {{}} }}, "ground": "gnd",
          "nets": ["gnd", "hub__BMP__VCC"], "scene_pins": {pins}, "parts": [] }}"#
        )
    };
    netlist::parse(text(r#"["hub__BMP__VCC"]"#).as_bytes()).unwrap();
    let refused = netlist::parse(text(r#"["nowhere"]"#).as_bytes()).unwrap_err();
    assert_eq!(refused[0].code(), "netlist.unknown_net");
}

/// The nets a module's `supplies` and `ground` name must be nets of the file, and each that is
/// not is named where it stands.
#[test]
fn a_modules_pins_name_nets() {
    let text = |supply: &str, ground: &str| {
        format!(
            r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "op": {{}} }},
          "ground": "gnd",
          "nets": ["gnd", "v5"],
          "modules": {{ "relay": {{ "supplies": [{{ "VCC": "{supply}" }}], "ground": "{ground}" }} }},
          "parts": [
            {{ "name": "relay__r1", "kind": "resistor", "pins": {{ "a": "v5", "b": "gnd" }},
              "resistance": {{ "value": 1000.0, "unit": "ohm" }}, "ratings": {{ "power": null }} }}
          ]
        }}"#
        )
    };
    netlist::parse(text("v5", "gnd").as_bytes()).unwrap();
    for (supply, ground) in [("nowhere", "gnd"), ("v5", "nowhere")] {
        let refused = netlist::parse(text(supply, ground).as_bytes()).unwrap_err();
        let codes: Vec<&str> = refused.iter().map(|d| d.code()).collect();
        assert_eq!(codes, ["netlist.unknown_net"]);
    }
}

#[test]
fn pin_capacitance_names_a_part_and_holds_farads() {
    let with = |map: &str| {
        format!(
            r#"{{
      "version": 1,
      "seed": 1,
      "analysis": {{ "op": {{}} }},
      "ground": "gnd",
      "nets": ["gnd", "a"],
      "pin_capacitance": {map},
      "parts": [{{ "name": "r1", "kind": "resistor", "pins": {{ "a": "a", "b": "gnd" }}, "resistance": {{ "value": 1000, "unit": "ohm" }}, "ratings": {{ "power": null }} }}]
    }}"#
        )
    };
    let netlist = netlist::parse(with(r#"{ "r1": 2e-12 }"#).as_bytes()).unwrap();
    let (r1, _) = netlist.parts().next().unwrap();
    assert_eq!(netlist.pin_farads(r1), Some(2e-12));
    let netlist = netlist::parse(with("{}").as_bytes()).unwrap();
    assert_eq!(netlist.pin_farads(r1), None);
    for map in [r#"{ "r2": 2e-12 }"#, r#"{ "r1": -1e-12 }"#] {
        let err = netlist::parse(with(map).as_bytes()).unwrap_err();
        assert_eq!(err.len(), 1, "{map}: {err:?}");
        assert_eq!(err[0].code(), "netlist.value", "{map}");
    }
}
