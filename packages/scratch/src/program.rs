//! The compiled ESP32 programs that only tests read, as `scripts/esp32_programs.py` keeps them.

use std::fs;
use std::path::Path;

use miniz_oxide::inflate::decompress_to_vec_zlib;
use sha2::{Digest, Sha256};

/// The bytes of the test program `path`: the file itself, or what `path` with `.delta` after it
/// makes of its base. `scripts/esp32_programs.py` writes a delta and says what it holds.
pub fn program(path: &Path) -> Vec<u8> {
    if path.is_file() {
        return fs::read(path).unwrap();
    }
    let delta = path.with_added_extension("delta");
    let name = delta.display();
    let delta = fs::read(&delta).unwrap_or_else(|why| panic!("{name}: {why}"));
    let line = delta.iter().position(|&byte| byte == b'\n').unwrap();
    let base = path.with_file_name(str::from_utf8(&delta[..line]).unwrap());
    let base = fs::read(&base).unwrap_or_else(|why| panic!("{}: {why}", base.display()));
    let (hash, body) = delta[line + 1..].split_at(32);
    let body = decompress_to_vec_zlib(body).unwrap_or_else(|why| panic!("{name}: {why}"));

    let (mut rest, mut out) = (&body[..], Vec::new());
    while !rest.is_empty() {
        let mut take = |count: usize| rest.split_off(..count).unwrap();
        let [new, start, same] =
            [(); 3].map(|()| u32::from_le_bytes(take(4).try_into().unwrap()) as usize);
        out.extend_from_slice(take(new));
        let pairs = take(same).iter().zip(&base[start..]);
        out.extend(pairs.map(|(a, b)| a.wrapping_add(*b)));
    }
    let made = Sha256::digest(&out);
    assert_eq!(made[..], *hash, "{name}: its base has changed");
    out
}
