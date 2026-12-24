//! What the classic ESP32's tests start a chip from.

mod analog;
mod bridge;
mod counts;
mod i2c;
mod libraries;
mod pulses;
pub mod run;
mod sleeps;
mod spi;
mod symbols;
mod together;
mod wifi;
pub mod wired;

use std::path::PathBuf;

use orbe_espressif::esp32::{Boot, Esp32, Revision};
use sha2::{Digest, Sha256};

/// One of Espressif's ROM ELFs, as `packages/engine/scripts/blobs.sh` files it.
pub struct Rom {
    pub name: &'static str,
    pub revision: Revision,
    /// The first line it prints.
    pub banner: &'static str,
    sha256: &'static str,
}

/// The ROM of chip revisions 0 and 1, and that of revision 3.
pub const ROMS: [Rom; 2] = [
    Rom {
        name: "the revision 0 ROM",
        revision: Revision::V1,
        banner: "ets Jun  8 2016 00:22:57",
        sha256: "bef39889393de40d7ae8dcf1cfe0bba32435a96a0b6ec35839724a9fddd6049f",
    },
    Rom {
        name: "the revision 3 ROM",
        revision: Revision::V3,
        banner: "ets Jul 29 2019 12:21:46",
        sha256: "920b70635440517866aab2230964a570d2cf2b676658d93c52fbac108c1cca31",
    },
];

impl Rom {
    /// The ELF from the folder `packages/engine/scripts/blobs.sh` fills: `$ORBE_BLOBS`, else
    /// `$XDG_CACHE_HOME/orbe/blobs`, else `~/.cache/orbe/blobs`.
    pub fn bytes(&self) -> Vec<u8> {
        let set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
        let folder = set("ORBE_BLOBS").map(PathBuf::from).unwrap_or_else(|| {
            set("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(set("HOME").expect("HOME")).join(".cache"))
                .join("orbe/blobs")
        });
        let path = folder.join(self.sha256);
        let elf = std::fs::read(&path).unwrap_or_else(|_| {
            panic!(
                "{}, {}, is not in {}; run packages/engine/scripts/blobs.sh",
                self.name,
                self.sha256,
                folder.display()
            )
        });
        let hash: String = Sha256::digest(&elf)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hash, self.sha256, "{}", path.display());
        elf
    }
}

/// The 4 MB flash `arduino-cli upload` leaves with the sketch in the folder `name`.
pub fn flash(name: &str) -> Vec<u8> {
    let shared = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/esp32");
    let dio = shared.with_file_name("esp32-dio");
    let folder = if dio.join(name).is_dir() {
        &dio
    } else {
        &shared
    };
    let mut flash = vec![0xff; 1 << 22];
    let parts = [
        (0x1000, folder.join("bootloader.bin")),
        (0x8000, shared.join("partitions.bin")),
        (0xe000, shared.join("boot_app0.bin")),
        (0x1_0000, folder.join(format!("{name}/{name}.ino.bin"))),
    ];
    for (at, path) in parts {
        let bytes = std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        flash[at..at + bytes.len()].copy_from_slice(&bytes);
    }
    flash
}

/// A chip with `rom` and `flash`, as its supply comes up.
pub fn chip(rom: &Rom, flash: Vec<u8>, nets: &[u8]) -> Esp32 {
    let boot = Boot {
        revision: rom.revision,
        rom: &rom.bytes(),
        flash: flash.into(),
        nets,
    };
    Esp32::power_on(&boot).unwrap()
}
