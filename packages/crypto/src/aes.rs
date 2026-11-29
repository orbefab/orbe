//! The AES block cipher (FIPS 197), from the `aes` crate, and its block modes (NIST SP 800-38A).
//!
//! AES-128, AES-192 (for the classic ESP32's accelerator) and AES-256, plus ECB, CBC, OFB, CTR
//! (32-bit and 128-bit counter increment), CFB8 and CFB128.

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256, Block};

/// Block cipher mode of operation (NIST SP 800-38A).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockMode {
    Ecb,
    Cbc,
    Ofb,
    Ctr { inc128: bool },
    Cfb8,
    Cfb128,
}

/// An AES key, expanded for a 128-, 192- or 256-bit key.
#[derive(Clone, Debug)]
pub struct AesKey(Cipher);

#[derive(Clone, Debug)]
enum Cipher {
    Aes128(Aes128),
    Aes192(Aes192),
    Aes256(Aes256),
}

impl AesKey {
    /// Expands a 16-, 24- or 32-byte key.
    pub fn new(key: &[u8]) -> Option<AesKey> {
        let cipher = match key.len() {
            16 => Cipher::Aes128(Aes128::new_from_slice(key).ok()?),
            24 => Cipher::Aes192(Aes192::new_from_slice(key).ok()?),
            32 => Cipher::Aes256(Aes256::new_from_slice(key).ok()?),
            _ => return None,
        };
        Some(AesKey(cipher))
    }

    /// The AES-128 cipher, when this is a 128-bit key.
    pub(crate) fn aes128(&self) -> Option<&Aes128> {
        match &self.0 {
            Cipher::Aes128(cipher) => Some(cipher),
            _ => None,
        }
    }

    /// Encrypts one 16-byte block.
    pub fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut block = Block::from(*input);
        match &self.0 {
            Cipher::Aes128(cipher) => cipher.encrypt_block(&mut block),
            Cipher::Aes192(cipher) => cipher.encrypt_block(&mut block),
            Cipher::Aes256(cipher) => cipher.encrypt_block(&mut block),
        }
        block.into()
    }

    /// Decrypts one 16-byte block.
    pub fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut block = Block::from(*input);
        match &self.0 {
            Cipher::Aes128(cipher) => cipher.decrypt_block(&mut block),
            Cipher::Aes192(cipher) => cipher.decrypt_block(&mut block),
            Cipher::Aes256(cipher) => cipher.decrypt_block(&mut block),
        }
        block.into()
    }

    /// Transforms `input` in `mode`, updating `iv` in place.
    ///
    /// `encrypt` selects encryption vs decryption for ECB, CBC, CFB8 and CFB128; OFB and CTR
    /// always apply the forward cipher regardless of `encrypt`.
    ///
    /// # Panics
    ///
    /// When `input` is not a whole number of 16-byte blocks in any mode other than
    /// [`BlockMode::Cfb8`].
    pub fn transform(
        &self,
        mode: BlockMode,
        encrypt: bool,
        iv: &mut [u8; 16],
        input: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::with_capacity(input.len());
        let whole_blocks = || {
            let (blocks, remainder) = input.as_chunks::<16>();
            assert!(
                remainder.is_empty(),
                "AES {mode:?} expects whole 16-byte blocks, got {} bytes",
                input.len()
            );
            blocks
        };
        match mode {
            BlockMode::Ecb => {
                for block in whole_blocks() {
                    let result = if encrypt {
                        self.encrypt_block(block)
                    } else {
                        self.decrypt_block(block)
                    };
                    out.extend_from_slice(&result);
                }
            }
            BlockMode::Cbc => {
                for block in whole_blocks() {
                    if encrypt {
                        let xored = xor_block(block, iv);
                        let cipher = self.encrypt_block(&xored);
                        *iv = cipher;
                        out.extend_from_slice(&cipher);
                    } else {
                        let plain = xor_block(&self.decrypt_block(block), iv);
                        *iv = *block;
                        out.extend_from_slice(&plain);
                    }
                }
            }
            BlockMode::Ofb => {
                for block in whole_blocks() {
                    let stream = self.encrypt_block(iv);
                    *iv = stream;
                    out.extend_from_slice(&xor_block(block, &stream));
                }
            }
            BlockMode::Ctr { inc128 } => {
                for block in whole_blocks() {
                    let stream = self.encrypt_block(iv);
                    out.extend_from_slice(&xor_block(block, &stream));
                    increment_counter(iv, inc128);
                }
            }
            BlockMode::Cfb8 => {
                for &byte in input {
                    let stream = self.encrypt_block(iv);
                    let produced = byte ^ stream[0];
                    iv.copy_within(1..16, 0);
                    iv[15] = if encrypt { produced } else { byte };
                    out.push(produced);
                }
            }
            BlockMode::Cfb128 => {
                for block in whole_blocks() {
                    let stream = self.encrypt_block(iv);
                    let produced = xor_block(block, &stream);
                    *iv = if encrypt { produced } else { *block };
                    out.extend_from_slice(&produced);
                }
            }
        }
        out
    }
}

fn xor_block(a: &[u8; 16], b: &[u8; 16]) -> [u8; 16] {
    std::array::from_fn(|i| a[i] ^ b[i])
}

fn increment_counter(counter: &mut [u8; 16], inc128: bool) {
    if inc128 {
        let next = u128::from_be_bytes(*counter).wrapping_add(1);
        *counter = next.to_be_bytes();
    } else {
        let low = u32::from_be_bytes([counter[12], counter[13], counter[14], counter[15]])
            .wrapping_add(1);
        counter[12..16].copy_from_slice(&low.to_be_bytes());
    }
}
