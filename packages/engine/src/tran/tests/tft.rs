//! The `st7789` examples against their batch runs: in seeded chunks, and with switch contacts
//! that land behind where the panel has run, so it runs again from its last commit.

use crate::name::Name;
use crate::netlist::{Appended, Contact};
use crate::session::{BUDGET, Input, Setting, Status};
use crate::tran::{self, Rows};

use super::super::*;
use super::fixtures::transient;
use super::session::{assert_same_folder, chunks_write_the_batch_folder, example, finish};

const EXAMPLES: [&str; 3] = ["st7789-adafruit", "st7789-tft-espi", "st7789-faults"];
const MS: u64 = 1_000_000_000;

#[test]
fn each_example_in_chunks_writes_the_batch_folder() {
    for (k, name) in (0..).zip(EXAMPLES) {
        chunks_write_the_batch_folder(name, u64::MAX, BUDGET, 0x5eed_0020 + k);
    }
}

/// `packages/engine/tests/circuits/<name>` with a switch, `sw1`, open at first, that puts
/// 10 kohm on its 3.3 V rail when closed. The panel and the replay read nothing of it.
fn with_switch(name: &str) -> Vec<u8> {
    let mut json: serde_json::Value = serde_json::from_slice(&example(name, u64::MAX)).unwrap();
    json["nets"].as_array_mut().unwrap().push("sw".into());
    let ohms = |value: f64| serde_json::json!({ "value": value, "unit": "ohm" });
    json["parts"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "name": "sw1",
            "kind": "switch",
            "pins": { "a": "sw", "b": "gnd" },
            "on_resistance": ohms(0.1),
            "off_resistance": ohms(1e9),
            "initial": "open",
            "events": [],
            "bounce": null,
        }),
        serde_json::json!({
            "name": "rsw",
            "kind": "resistor",
            "pins": { "a": "v3v3", "b": "sw" },
            "resistance": ohms(1e4),
            "ratings": { "power": null },
        }),
    ]);
    serde_json::to_vec(&json).unwrap()
}

/// A contact asked for 3 ms past each of twelve calls lands where it was asked, behind where
/// the panel ran, and the panel runs again from its last commit. The run writes the folder of
/// a batch run with those contacts appended: the same rows, frame memory, glass, warnings and
/// trace. The faults example takes its contacts across its early commands, its pixel writes,
/// the supply's loss and its return.
#[test]
fn contacts_behind_the_panel_leave_each_example_its_batch_run() {
    for name in EXAMPLES {
        let base = crate::netlist::parse(&with_switch(name)).unwrap();
        let whole = transient(&base);
        let stop = whole.stop.as_ps();
        let switch = Name::new("sw1").unwrap();
        let mut batch = base.clone();
        let id = batch.part_id(&switch).unwrap();
        let mut session = tran::record(base, &whole, Rows::Grid).unwrap();
        for k in 1..=12u64 {
            let now = stop * k / 13;
            assert_eq!(session.advance_to(Time::from_ps(now)), Status::Running);
            let to = if k % 2 == 1 {
                Contact::Closed
            } else {
                Contact::Open
            };
            let asked = Time::from_ps(now + 3 * MS);
            let input = Input {
                part: switch.clone(),
                at: asked,
                setting: Setting::Contact(to),
            };
            let applied = session.apply(&input).unwrap();
            assert_eq!(applied.at, asked, "{name}");
            batch.append(id, applied.at, Appended::Contact(to));
        }
        assert_eq!(session.advance_to(Time::from_ps(stop)), Status::Stopped);
        // The panel is the first core, in part order.
        let discarded = session.actives.discarded();
        assert!(
            discarded[0] > 0,
            "{name}: rewinds threw away {discarded:?} ps of each core"
        );
        let streamed = finish(session);
        let reference = crate::simulate(&batch);
        assert_same_folder(&[], &batch, &streamed, &reference);
    }
}

/// `st7789-adafruit` with the panel's `CS` on a net of its own that a source holds at `volts`,
/// apart from the replay's `CS`, as a GPIO drives a panel's `CS` while the SPI host drives none
/// of its own.
fn cs_held_at(volts: f64) -> crate::netlist::Netlist {
    let mut json: serde_json::Value =
        serde_json::from_slice(&example("st7789-adafruit", u64::MAX)).unwrap();
    json["nets"].as_array_mut().unwrap().push("lcs".into());
    let parts = json["parts"].as_array_mut().unwrap();
    for part in parts.iter_mut() {
        if part["name"] == "lcd1" {
            part["pins"]["CS"] = "lcs".into();
        }
    }
    parts.push(serde_json::json!({
        "name": "vcs",
        "kind": "voltage_source",
        "pins": { "p": "lcs", "n": "gnd" },
        "voltage": { "value": volts, "unit": "V" },
    }));
    crate::netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

/// The frame memory `netlist` ends with, and the codes of its warnings.
fn frame_and_codes(netlist: crate::netlist::Netlist) -> (Vec<u8>, Vec<&'static str>) {
    let whole = transient(&netlist);
    let stop = whole.stop;
    let mut session = tran::record(netlist, &whole, Rows::Grid).unwrap();
    assert_eq!(session.advance_to(stop), Status::Stopped);
    let frame = session
        .display(&Name::new("lcd1").unwrap())
        .unwrap()
        .image();
    let results = finish(session);
    let codes = results.diagnostics().iter().map(|d| d.code()).collect();
    (frame, codes)
}

/// A panel whose `CS` is off the records' own reads its `CS` at each record's end. Held low,
/// it takes every record and draws what the example draws. Held high, it is not selected and
/// takes none, quietly. Held between its VIL and VIH, it takes none and warns that its `CS`
/// is no low it reads.
#[test]
fn a_panel_with_its_own_cs_takes_the_records_while_that_cs_reads_low() {
    let base = crate::netlist::parse(&example("st7789-adafruit", u64::MAX)).unwrap();
    let (drawn, codes) = frame_and_codes(base);
    assert!(drawn.iter().any(|&byte| byte != 0));
    let (low, low_codes) = frame_and_codes(cs_held_at(0.0));
    assert_eq!(low, drawn);
    assert_eq!(low_codes, codes);
    let (high, high_codes) = frame_and_codes(cs_held_at(3.3));
    assert!(high.iter().all(|&byte| byte == 0));
    assert_eq!(high_codes, codes);
    let (between, between_codes) = frame_and_codes(cs_held_at(1.65));
    assert!(between.iter().all(|&byte| byte == 0));
    assert_eq!(
        between_codes
            .iter()
            .filter(|&&code| code == "chip.link_levels")
            .count(),
        1
    );
}
