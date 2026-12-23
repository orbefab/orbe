//! The AES accelerator. It encrypts or decrypts one block of 16 bytes at a time with a key of 128,
//! 192 or 256 bits.
//!
//! Code writes the key and the mode, then a block to the text registers, and stores 1 to
//! `AES_START_REG`. The text registers then hold the result. The real block takes at most 22
//! cycles of its clock for it. The model is done at the store, so `AES_IDLE_REG` always reads 1.
//! It refuses a store to `AES_ENDIAN`, which IDF leaves at its reset value.
//!
//! IDF v5.5.5, `components/soc/esp32/include/soc/hwcrypto_reg.h` and
//! `components/hal/esp32/include/hal/aes_ll.h`, and ESP32 TRM v5.5, chapter 22.

use orbe_crypto::aes::AesKey;

use super::blocks::Refused;

pub(crate) const BASE: u32 = 0x3ff0_1000;

const START: u32 = 0x00;
const IDLE: u32 = 0x04;
const MODE: u32 = 0x08;
const KEY: std::ops::Range<u32> = 0x10..0x30;
const TEXT: std::ops::Range<u32> = 0x30..0x40;
/// `AES_MODE_REG`'s bit for a decryption. Bits 0 and 1 are the key's length, 0 for 128 bits.
const DECRYPT: u32 = 1 << 2;

pub(crate) const PART: &str = "the AES accelerator";

#[derive(Clone, Debug, Default)]
pub(crate) struct Aes {
    mode: u32,
    key: [u32; 8],
    text: [u32; 4],
}

fn word(range: &std::ops::Range<u32>, offset: u32) -> usize {
    ((offset - range.start) / 4) as usize
}

impl Aes {
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        match offset {
            IDLE => Some(1),
            MODE => Some(self.mode),
            _ if TEXT.contains(&offset) => Some(self.text[word(&TEXT, offset)]),
            _ => None,
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        match offset {
            START if value & 1 != 0 => return Some(self.run()),
            START => {}
            MODE => self.mode = value,
            _ if KEY.contains(&offset) => self.key[word(&KEY, offset)] = value,
            _ if TEXT.contains(&offset) => self.text[word(&TEXT, offset)] = value,
            _ => return None,
        }
        Some(Ok(()))
    }

    fn run(&mut self) -> Result<(), Refused> {
        let length = (self.mode & 3) as usize;
        if self.mode & !(DECRYPT | 3) != 0 || length == 3 {
            return Err(Refused::Setting(PART, "a mode that is none of its six"));
        }
        let key: Vec<u8> = (self.key.iter())
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let key = AesKey::new(&key[..16 + 8 * length]).expect("a key of 16, 24 or 32 bytes");
        let mut block = [0; 16];
        for (bytes, word) in block.as_chunks_mut().0.iter_mut().zip(self.text) {
            *bytes = word.to_le_bytes();
        }
        let block = match self.mode & DECRYPT {
            0 => key.encrypt_block(&block),
            _ => key.decrypt_block(&block),
        };
        for (word, bytes) in self.text.iter_mut().zip(block.as_chunks().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of FIPS 197, appendix C.
    #[test]
    fn it_encrypts_and_decrypts_with_each_key_length() {
        let bytes = |start: u32| 0x0302_0100 + start * 0x0101_0101;
        let plain = [0x3322_1100, 0x7766_5544, 0xbbaa_9988, 0xffee_ddcc];
        let cipher = [
            [0xd8e0_c469, 0x3004_7b6a, 0x80b7_cdd8, 0x5ac5_b470],
            [0xa47c_a9dd, 0xe0df_4c86, 0xa070_af6e, 0x9171_0dec],
            [0xcab7_a28e, 0xbf45_6751, 0x9049_fcea, 0x8960_494b],
        ];
        for (mode, cipher) in (0..).zip(cipher) {
            let mut aes = Aes::default();
            for k in 0..8 {
                aes.write(KEY.start + 4 * k, bytes(4 * k)).unwrap().unwrap();
            }
            for (mode, from, to) in [(mode, plain, cipher), (mode | DECRYPT, cipher, plain)] {
                aes.write(MODE, mode).unwrap().unwrap();
                for (k, word) in (0..).zip(from) {
                    aes.write(TEXT.start + 4 * k, word).unwrap().unwrap();
                }
                aes.write(START, 1).unwrap().unwrap();
                assert_eq!(aes.read(IDLE), Some(1));
                let text = [0, 4, 8, 12].map(|k| aes.read(TEXT.start + k).unwrap());
                assert_eq!(text, to, "mode {mode}");
            }
        }
        let mut aes = Aes::default();
        aes.write(MODE, 3).unwrap().unwrap();
        assert!(aes.write(START, 1).unwrap().is_err());
        assert!(aes.write(0x40, 0).is_none());
    }
}
