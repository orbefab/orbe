pub mod elf;

pub use orbe_xtensa::harness::{Pieces, Straight, run_in_pieces};
use sha2::{Digest, Sha256};

pub fn fixture_path(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

pub fn read_fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixture_path(name)).unwrap_or_else(|err| panic!("fixture {name}: {err}"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A board fixture: its `key: value` header and the UART text after `---`.
pub struct Fixture {
    pub body: String,
}

impl Fixture {
    pub fn read(name: &str) -> Fixture {
        let text = String::from_utf8(read_fixture(name)).unwrap();
        let (head, body) = text.split_once("---\n").expect("fixture has a --- line");
        for line in head.lines() {
            line.split_once(": ").expect("header line is key: value");
        }
        Fixture {
            body: body.to_string(),
        }
    }
}

pub fn bytes_of(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
