//! The record that says which app an ESP32 starts. An upload from the Arduino IDE or
//! `arduino-cli` writes it beside the bootloader, the partition table and the app, as the
//! core's `boot_app0.bin`. A build leaves it out, so a scene has no file for it, and orbe
//! writes it as the upload does. Without it the bootloader erases a sector to write its own.

use std::ops::Range;

use orbe_engine::blob::{Blobs, Sha256};
use serde_json::{Value, json};

/// Where the partition table is, the most it takes, and a row's length and first two bytes.
/// `components/bootloader_support/include/esp_flash_partitions.h`, IDF v5.5.5.
const TABLE: u64 = 0x8000;
const TABLE_BYTES: usize = 0xc00;
const ROW: usize = 32;
const ROW_MAGIC: [u8; 2] = [0xaa, 0x50];
/// The type and the subtype of the partition that holds the record, `otadata`.
const OTADATA: [u8; 2] = [0x01, 0x00];
/// The record is kept twice, each copy at the start of a sector of its own.
const SECTOR: usize = 0x1000;
/// The bytes of the flash the engine gives an ESP32.
const FLASH: u64 = 4 << 20;

/// Adds the record to `flash`, the regions of an ESP32's flash. A flash whose table has no
/// `otadata` inside the flash, or that already has a region there, stays as it is.
pub(crate) fn add(flash: &mut Vec<Value>, blobs: &mut Blobs) {
    let Some(at) = otadata(flash, blobs) else {
        return;
    };
    let record = record();
    let end = at + record.len() as u64;
    let taken = |region: &Value| span(region).is_none_or(|s| s.start < end && at < s.end);
    if end > FLASH || flash.iter().any(taken) {
        return;
    }
    let bytes = record.len();
    let sha256 = blobs.add(record.into());
    flash.push(json!({ "offset": at, "sha256": sha256.to_string(), "bytes": bytes }));
}

/// The bytes of the flash `region` fills.
fn span(region: &Value) -> Option<Range<u64>> {
    let start = region["offset"].as_u64()?;
    Some(start..start.checked_add(region["bytes"].as_u64()?)?)
}

/// Where the partition table in `flash` puts `otadata`, when it has room for both copies.
fn otadata(flash: &[Value], blobs: &Blobs) -> Option<u64> {
    let region = (flash.iter()).find(|r| span(r).is_some_and(|s| s.contains(&TABLE)))?;
    let bytes = blobs.get(&Sha256::parse(region["sha256"].as_str()?)?)?;
    let table = bytes.get(usize::try_from(TABLE - span(region)?.start).ok()?..)?;
    let word = |row: &[u8; ROW], at: usize| {
        u32::from_le_bytes([row[at], row[at + 1], row[at + 2], row[at + 3]])
    };
    let (rows, _) = table.as_chunks::<ROW>();
    (rows.iter().take(TABLE_BYTES / ROW))
        .take_while(|row| row.starts_with(&ROW_MAGIC))
        .find(|row| row[2..4] == OTADATA && word(row, 8) as usize >= 2 * SECTOR)
        .map(|row| u64::from(word(row, 4)))
}

/// Both copies, the bytes of `boot_app0.bin` in the Arduino core 3.3.12. The bootloader starts
/// the app the higher sequence number names, and 1 is the first, `ota_0`. The second copy's 0
/// has a CRC that holds too, so ESP-IDF counts it as a record when a sketch asks whether it can
/// roll back.
fn record() -> Vec<u8> {
    let mut bytes = vec![0xff; 2 * SECTOR];
    for (copy, sequence) in bytes.as_chunks_mut::<SECTOR>().0.iter_mut().zip([1u32, 0]) {
        // `esp_ota_select_entry_t`: the number, a label and a state left unset, and the CRC.
        copy[..4].copy_from_slice(&sequence.to_le_bytes());
        copy[28..32].copy_from_slice(&crc(sequence).to_le_bytes());
    }
    bytes
}

/// `bootloader_common_ota_select_crc`: the ROM's `esp_rom_crc32_le` of the number, started at
/// `UINT32_MAX`. The ROM inverts the CRC on its way in and out.
fn crc(sequence: u32) -> u32 {
    !(0..32).fold(sequence, |crc, _| (crc >> 1) ^ (0xedb8_8320 * (crc & 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: [u8; 2], offset: u32, size: u32) -> Vec<u8> {
        let mut row = [&ROW_MAGIC[..], &kind].concat();
        row.extend(offset.to_le_bytes());
        row.extend(size.to_le_bytes());
        row.resize(ROW, 0);
        row
    }

    /// The regions of a flash that holds `files`, each with its offset, once the record is added.
    fn flash(files: &[(u64, Vec<u8>)]) -> Vec<(u64, Vec<u8>)> {
        let mut blobs = Blobs::new();
        let mut flash: Vec<Value> = (files.iter())
            .map(|(offset, bytes)| {
                let sha256 = blobs.add(bytes.clone().into()).to_string();
                json!({ "offset": offset, "sha256": sha256, "bytes": bytes.len() })
            })
            .collect();
        add(&mut flash, &mut blobs);
        let bytes = |r: &Value| {
            let sha256 = Sha256::parse(r["sha256"].as_str().unwrap()).unwrap();
            blobs.get(&sha256).unwrap().to_vec()
        };
        (flash.iter())
            .map(|r| (r["offset"].as_u64().unwrap(), bytes(r)))
            .collect()
    }

    #[test]
    fn the_record_is_the_file_an_arduino_upload_writes() {
        let fixtures = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../socs/espressif/tests/fixtures/esp32"
        );
        let file = |name: &str| std::fs::read(format!("{fixtures}/{name}")).unwrap();
        let table = (TABLE, file("partitions.bin"));
        let found = flash(std::slice::from_ref(&table));
        assert!(found == [table, (0xe000, file("boot_app0.bin"))]);
    }

    #[test]
    fn the_record_goes_where_the_table_puts_otadata() {
        let app = row([0x00, 0x10], 0x2_0000, 0x10_0000);
        let table = (TABLE, [app, row(OTADATA, 0x1_2000, 0x2000)].concat());
        assert_eq!(flash(&[table])[1].0, 0x1_2000);
    }

    #[test]
    fn a_flash_with_no_room_for_the_record_or_its_own_stays_as_it_is() {
        let table = |rows: &[Vec<u8>]| (TABLE, rows.concat());
        let ota = || row(OTADATA, 0xe000, 0x2000);
        let nvs = row([0x01, 0x02], 0x9000, 0x5000);
        for files in [
            vec![table(&[nvs])],
            vec![table(&[row(OTADATA, 0xe000, 0x1000)])],
            vec![table(&[ota()]), (0xf000, vec![0; 32])],
            // A table for a larger flash, or a damaged one. A real chip prints its error.
            vec![table(&[row(OTADATA, 0x3f_f000, 0x2000)])],
            vec![table(&[row(OTADATA, 0xffff_f000, 0x2000)])],
            // One image of the whole flash, blank at the record.
            vec![(0, [vec![0xff; 0x8000], ota(), vec![0xff; 0x8000]].concat())],
            vec![(0x1000, vec![0xe9; 32])],
            vec![(TABLE, vec![0xff; 0xc00])],
        ] {
            assert_eq!(flash(&files), files);
        }
    }
}
