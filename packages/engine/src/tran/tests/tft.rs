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
