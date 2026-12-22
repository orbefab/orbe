//! What the classic ESP32's tests start a chip from.

use std::path::PathBuf;

use orbe_espressif::esp32::Revision;
use sha2::{Digest, Sha256};

/// One of Espressif's ROM ELFs, as `packages/engine/scripts/blobs.sh` files it.
pub struct Rom {
    pub name: &'static str,
    pub revision: Revision,
    sha256: &'static str,
}

/// The ROM of chip revisions 0 and 1, and that of revision 3.
pub const ROMS: [Rom; 2] = [
    Rom {
        name: "the revision 0 ROM",
        revision: Revision::V1,
        sha256: "bef39889393de40d7ae8dcf1cfe0bba32435a96a0b6ec35839724a9fddd6049f",
    },
    Rom {
        name: "the revision 3 ROM",
        revision: Revision::V3,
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
