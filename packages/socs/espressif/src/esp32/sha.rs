//! The SHA accelerator. It hashes SHA-1, SHA-256, SHA-384 and SHA-512 one block at a time.
//!
//! Code writes a block to the text registers and stores to the algorithm's `START` for the
//! first block, or its `CONTINUE` for a later one. A store to `LOAD` puts the digest so far in
//! the text registers. The state of SHA-1, SHA-256 and the two of 64-bit words are apart. Each
//! step is done at its store, so `BUSY` always reads 0.
//!
//! IDF v5.5.5, `components/soc/esp32/include/soc/hwcrypto_reg.h` and
//! `components/hal/esp32/include/hal/sha_ll.h`, and ESP32 TRM v5.5, chapter 24.

use crate::crypto::sha::{SHA256_IV, SHA384_IV, SHA512_IV, compress_256, compress_512};

pub(crate) const BASE: u32 = 0x3ff0_3000;

const TEXT_WORDS: usize = 32;
const COMMANDS: u32 = 0x80;
const END: u32 = 0xc0;
const SHA1_IV: [u32; 5] = [
    0x6745_2301,
    0xefcd_ab89,
    0x98ba_dcfe,
    0x1032_5476,
    0xc3d2_e1f0,
];

#[derive(Clone, Debug, Default)]
pub(crate) struct Sha {
    text: [u32; TEXT_WORDS],
    sha1: [u32; 5],
    sha256: [u32; 8],
    sha512: [u64; 8],
}

impl Sha {
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            0..COMMANDS => Some(self.text[(offset / 4) as usize]),
            COMMANDS..END if offset & 0xc == 0xc => Some(0),
            _ => None,
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<()> {
        if offset < COMMANDS {
            self.text[(offset / 4) as usize] = value;
            return Some(());
        }
        if offset >= END || offset & 0xc == 0xc {
            return None;
        }
        if value & 1 != 0 {
            self.run((offset - COMMANDS) >> 4, offset & 0xc);
        }
        Some(())
    }

    fn run(&mut self, algorithm: u32, step: u32) {
        const START: u32 = 0x0;
        const LOAD: u32 = 0x8;
        let block: Vec<u8> = self
            .text
            .iter()
            .flat_map(|word| word.to_be_bytes())
            .collect();
        let first = step == START;
        match algorithm {
            0 if step == LOAD => self.text[..5].copy_from_slice(&self.sha1),
            0 => {
                if first {
                    self.sha1 = SHA1_IV;
                }
                orbe_crypto::sha1::compress(&mut self.sha1, &block[..64]);
            }
            1 if step == LOAD => self.text[..8].copy_from_slice(&self.sha256),
            1 => {
                if first {
                    self.sha256 = SHA256_IV;
                }
                compress_256(&mut self.sha256, &block[..64]);
            }
            _ if step == LOAD => {
                for (pair, word) in self.text.chunks_mut(2).zip(self.sha512) {
                    pair.copy_from_slice(&[(word >> 32) as u32, word as u32]);
                }
            }
            _ => {
                if first {
                    self.sha512 = if algorithm == 2 { SHA384_IV } else { SHA512_IV };
                }
                compress_512(&mut self.sha512, &block);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FIPS 180-4's one-block message, `abc`, through one algorithm.
    fn abc(algorithm: u32, words: u32) -> Vec<u32> {
        let mut sha = Sha::default();
        let last = if algorithm < 2 { 15 } else { 31 };
        sha.write(0, 0x6162_6380);
        sha.write(4 * last, 24);
        let command = COMMANDS + 0x10 * algorithm;
        sha.write(command, 1).unwrap();
        assert_eq!(sha.read(command + 0xc), Some(0), "not busy");
        sha.write(command + 0x8, 1).unwrap();
        (0..words).map(|k| sha.read(4 * k).unwrap()).collect()
    }

    #[test]
    fn each_algorithm_hashes_abc() {
        assert_eq!(
            abc(0, 5),
            [
                0xa999_3e36,
                0x4706_816a,
                0xba3e_2571,
                0x7850_c26c,
                0x9cd0_d89d
            ]
        );
        assert_eq!(abc(1, 2), [0xba78_16bf, 0x8f01_cfea]);
        assert_eq!(abc(2, 2), [0xcb00_753f, 0x45a3_5e8b]);
        assert_eq!(abc(3, 2), [0xddaf_35a1, 0x9361_7aba]);
    }
}
