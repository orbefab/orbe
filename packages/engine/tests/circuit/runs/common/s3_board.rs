//! An ESP32-S3 with one I2C part beside it, on the wires of
//! `packages/engine/tests/circuits/esp32s3-touch`, running a program of
//! `packages/engine/tests/firmware/esp32s3/arduino/stock`. A test sees what a person at the serial
//! monitor sees.

use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;
use orbe_engine::{Input, Rejected, SerialCursor, Session, Setting, Status};
use orbe_model::Time;
use serde_json::{Value, json};

use super::repo;

pub const MS: u64 = 1_000_000_000;

/// The part `name` of a netlist.
pub fn part<'n>(netlist: &'n mut Value, name: &str) -> &'n mut Value {
    (netlist["parts"].as_array_mut().unwrap().iter_mut())
        .find(|part| part["name"] == name)
        .unwrap()
}

pub fn volts(name: &str, net: &str, volts: f64) -> Value {
    json!({
        "name": name, "kind": "voltage_source", "pins": { "p": net, "n": "gnd" },
        "voltage": { "value": volts, "unit": "V" },
    })
}

pub fn ohms(name: &str, a: &str, b: &str, ohm: f64) -> Value {
    json!({
        "name": name, "kind": "resistor", "pins": { "a": a, "b": b },
        "resistance": { "value": ohm, "unit": "ohm" }, "ratings": { "power": null },
    })
}

pub struct Board {
    pub session: Session,
    serial: SerialCursor,
    text: String,
}

impl Board {
    /// The board with `sketch` on it, once it has found its chip, which it says with a line that
    /// starts with `ready`, or has said `not_found`. Each of `pins` is a pin of the ESP32-S3 that
    /// the sketch reads, and what a source `v<pin>` puts on it. `change` puts the I2C part `u2` in
    /// the netlist, and has the last word on it.
    pub fn new(
        sketch: &str,
        not_found: &str,
        pins: &[(&str, f64)],
        change: impl FnOnce(&mut Value),
    ) -> Board {
        let mut blobs = Blobs::new();
        let mut blob = |bytes: Vec<u8>| {
            let named = json!({ "sha256": Sha256::of(&bytes).to_string(), "bytes": bytes.len() });
            blobs.add(bytes.into());
            named
        };
        let fixtures = repo("packages/scene/tests/fixtures");
        let own = format!("esp32s3-stock-{sketch}/partitions.bin");
        let table = if fixtures.join(&own).is_file() {
            own
        } else {
            "esp32s3-stock-blink/partitions.bin".to_string()
        };
        let flash = [
            (0x8000, table),
            (0x1_0000, format!("esp32s3-stock-{sketch}/app.bin")),
        ]
        .map(|(offset, file)| {
            let mut region = blob(orbe_scratch::program(&fixtures.join(file)));
            region["offset"] = json!(offset);
            region
        });
        let rom = blob(std::fs::read(repo("packages/scene/rom/esp32s3_rev0_rom.elf")).unwrap());

        let path = "packages/engine/tests/circuits/esp32s3-touch/netlist.json";
        let mut netlist: Value =
            serde_json::from_slice(&std::fs::read(repo(path)).unwrap()).unwrap();
        netlist["analysis"]["transient"]["stop_ps"] = json!(20_000 * MS);
        for &(pin, level) in pins {
            netlist["nets"].as_array_mut().unwrap().push(json!(pin));
            part(&mut netlist, "u1")["pins"][pin] = json!(pin);
            let parts = netlist["parts"].as_array_mut().unwrap();
            parts.push(volts(&format!("v{pin}"), pin, level));
        }
        let chip = part(&mut netlist, "u1");
        chip["rom"] = rom;
        chip["firmware"]["flash"] = json!(flash);
        chip.as_object_mut().unwrap().remove("console");
        (netlist["parts"].as_array_mut().unwrap()).retain(|part| part["name"] != "rkeep");
        change(&mut netlist);
        let json = serde_json::to_vec(&netlist).unwrap();
        let mut board = Board {
            session: Session::open_json(&json, &blobs).unwrap(),
            serial: SerialCursor::default(),
            text: String::new(),
        };
        while !(board.whole().lines()).any(|line| line.starts_with("ready") || line == not_found) {
            assert!(board.session.now().as_ps() < 5000 * MS, "{:?}", board.text);
            board.run(5);
        }
        board
    }

    pub fn run(&mut self, ms: u64) {
        let to = Time::from_ps(self.session.now().as_ps() + ms * MS);
        let status = self.session.advance_to(to);
        assert_ne!(status, Status::Faulted, "{:?}", self.session.fault());
        let (bytes, cursor) = self.session.serial_since(self.serial).unwrap();
        self.text
            .extend(bytes.iter().map(|byte| char::from(byte.byte)));
        self.serial = cursor;
    }

    pub fn apply(&mut self, part: &str, setting: Setting) {
        let input = Input {
            part: Name::new(part).unwrap(),
            at: self.session.now(),
            setting,
        };
        self.session.apply(&input).unwrap();
    }

    /// Sets the number `field` of a part, which may be at `value` already.
    pub fn level(&mut self, part: &str, field: &str, value: f64) {
        let input = Input {
            part: Name::new(part).unwrap(),
            at: self.session.now(),
            setting: Setting::Level {
                field: field.into(),
                value: Finite::new(value).unwrap(),
            },
        };
        match self.session.apply(&input) {
            Ok(_) | Err(Rejected::NoChange) => {}
            Err(why) => panic!("{part} {field} {value}: {why:?}"),
        }
    }

    /// The lines that have ended.
    fn whole(&self) -> &str {
        &self.text[..self.text.rfind('\n').map_or(0, |end| end + 1)]
    }

    /// The lines that ended since the last call.
    pub fn said(&mut self) -> Vec<String> {
        let lines = self.whole().lines().map(str::to_string).collect();
        self.text.drain(..self.whole().len());
        lines
    }

    pub fn assert_no_warning(&self) {
        let found = self.session.diagnostics();
        assert!(found.is_empty(), "{found:?}");
    }
}
