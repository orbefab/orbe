//! Files every copy of a chip needs, such as a ROM, which orbe carries so a project never
//! does. A chip of a kind [`BUILT_IN`] lists gets its file where the part sets none. A native
//! build with the `rom` feature holds each file. The browser build holds none: its Worker
//! fetches each file a Block's parts need, which [`needed`] names, and hands it to [`give`]
//! before the Block opens.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use orbe_engine::blob::Sha256;
use serde_json::Value;

/// A file orbe carries for each chip of one engine kind.
pub struct BuiltIn {
    /// The engine kind of the chip that needs it, such as `esp32s3`.
    pub kind: &'static str,
    /// Its file name, which the browser package ships it under.
    pub file: &'static str,
    /// The engine field it fills, such as `rom`.
    pub field: &'static str,
    /// Its SHA-256, as hex.
    pub sha256: &'static str,
    pub bytes: u64,
    /// Fills the field only for a chip that boots from flash, `firmware.flash`.
    pub flash_only: bool,
}

/// Every file orbe carries.
pub const BUILT_IN: &[BuiltIn] = &[
    BuiltIn {
        kind: "esp32s3",
        file: "esp32s3_rev0_rom.elf",
        field: "rom",
        sha256: "c0ce0f338d1de1bdc6efbef1591779a2a42c1ab7d759d3c6ae8ae63a7dd34cfd",
        bytes: 949_552,
        flash_only: true,
    },
    // Chip revision 3, which an ESP32-WROOM-32E carries. `src/preview.rs` holds it
    // back with its kind.
    #[cfg(feature = "preview")]
    BuiltIn {
        kind: "esp32",
        file: "esp32_rev300_rom.elf",
        field: "rom",
        sha256: "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31",
        bytes: 857_500,
        flash_only: true,
    },
];

#[cfg(feature = "rom")]
fn held(file: &str) -> Option<&'static [u8]> {
    match file {
        "esp32s3_rev0_rom.elf" => Some(include_bytes!("../rom/esp32s3_rev0_rom.elf")),
        #[cfg(feature = "preview")]
        "esp32_rev300_rom.elf" => Some(include_bytes!("../rom/esp32_rev300_rom.elf")),
        _ => None,
    }
}

#[cfg(not(feature = "rom"))]
fn held(_: &str) -> Option<&'static [u8]> {
    None
}

/// The files handed to [`give`], by name.
fn given() -> &'static Mutex<BTreeMap<&'static str, Arc<[u8]>>> {
    static GIVEN: Mutex<BTreeMap<&'static str, Arc<[u8]>>> = Mutex::new(BTreeMap::new());
    &GIVEN
}

/// Hands this process the file `file` of [`BUILT_IN`]. Refused when no entry names it, or
/// when `bytes` is not that file.
pub fn give(file: &str, bytes: &[u8]) -> Result<(), String> {
    let Some(entry) = BUILT_IN.iter().find(|entry| entry.file == file) else {
        return Err(format!("orbe carries no file `{file}`"));
    };
    if bytes.len() as u64 != entry.bytes || Sha256::of(bytes).to_string() != entry.sha256 {
        return Err(format!(
            "`{file}` is not the file orbe carries under that name"
        ));
    }
    given()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(entry.file, Arc::from(bytes));
    Ok(())
}

/// The bytes of `entry`, when this build holds them or they were handed in.
pub(crate) fn bytes(entry: &BuiltIn) -> Option<Arc<[u8]>> {
    if let Some(bytes) = held(entry.file) {
        return Some(Arc::from(bytes));
    }
    given()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(entry.file)
        .cloned()
}

/// Whether this process has `file`, held or handed in.
pub fn has(file: &str) -> bool {
    BUILT_IN
        .iter()
        .find(|entry| entry.file == file)
        .is_some_and(|entry| bytes(entry).is_some())
}

/// The entry that fills `field` of a chip of `kind` whose fields are `object`, when the part
/// sets none.
pub(crate) fn for_chip(
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<&'static BuiltIn> {
    BUILT_IN.iter().find(|entry| {
        entry.kind == kind
            && !object.contains_key(entry.field)
            && (!entry.flash_only
                || object
                    .get("firmware")
                    .is_some_and(|f| f.get("flash").is_some()))
    })
}

/// The files of [`BUILT_IN`] that the parts in `part_files` may need: those whose kind some
/// part's `model` names. `part_files` is each `part.jsonc`'s text.
pub fn needed<'a>(part_files: impl IntoIterator<Item = &'a str>) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    for text in part_files {
        if let Ok(value) = crate::read_value(text)
            && let Some(model) = value.get("model")
        {
            model_kinds(model, &mut kinds);
        }
    }
    BUILT_IN
        .iter()
        .filter(|entry| kinds.iter().any(|kind| kind == entry.kind))
        .map(|entry| entry.file)
        .collect()
}

/// Each `kind` in a part's `model`, its own or one of its named bodies'.
fn model_kinds(model: &Value, out: &mut Vec<String>) {
    match model {
        Value::Object(map) => {
            if let Some(kind) = map.get("kind").and_then(Value::as_str) {
                out.push(kind.to_string());
            }
            for inner in map.values() {
                if inner.is_object() || inner.is_array() {
                    model_kinds(inner, out);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|inner| model_kinds(inner, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_the_one_named_is_refused() {
        assert!(give("esp32s3_rev0_rom.elf", b"not a rom").is_err());
        assert!(give("other.elf", b"").is_err());
    }

    #[test]
    fn a_part_of_a_kind_that_needs_a_file_names_it() {
        let chip = r#"{ "model": { "kind": "esp32s3" } }"#;
        let led = r#"{ "model": { "kind": "led" } }"#;
        assert_eq!(needed([chip, led]), ["esp32s3_rev0_rom.elf"]);
        assert!(needed([led]).is_empty());
    }

    #[cfg(feature = "rom")]
    #[test]
    fn each_held_rom_is_the_one_the_table_names() {
        for entry in BUILT_IN {
            let bytes = bytes(entry).unwrap();
            assert_eq!(bytes.len() as u64, entry.bytes, "{}", entry.file);
            assert_eq!(Sha256::of(&bytes).to_string(), entry.sha256);
        }
    }
}
