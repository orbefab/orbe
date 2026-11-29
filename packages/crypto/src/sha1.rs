//! SHA-1 (FIPS 180-4 §6.1), from the `sha1` crate: the compression function the ESP32-S3's SHA
//! accelerator runs, and the hash HMAC-SHA1 runs over.

use ::sha1::Digest;
use ::sha1::digest::generic_array::GenericArray;

/// Initial hash value for SHA-1 (FIPS 180-4 §5.3.1). The crate keeps its own copy private, and
/// the accelerator starts a message from it.
pub const IV: [u32; 5] = [
    0x6745_2301,
    0xefcd_ab89,
    0x98ba_dcfe,
    0x1032_5476,
    0xc3d2_e1f0,
];

/// Compresses one or more 64-byte blocks with SHA-1 (FIPS 180-4 §6.1.2).
pub fn compress(state: &mut [u32; 5], bytes: &[u8]) {
    let (blocks, remainder) = bytes.as_chunks::<64>();
    debug_assert!(remainder.is_empty());
    for block in blocks {
        ::sha1::compress(state, std::slice::from_ref(GenericArray::from_slice(block)));
    }
}

/// SHA-1 over a message given in any number of pieces.
#[derive(Clone, Debug, Default)]
pub struct Sha1 {
    inner: ::sha1::Sha1,
}

impl Sha1 {
    pub fn new() -> Sha1 {
        Sha1 {
            inner: ::sha1::Sha1::new(),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        self.inner.update(data);
    }

    pub fn finish(self) -> [u8; 20] {
        self.inner.finalize().into()
    }
}

/// SHA-1 of `data`.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    ::sha1::Sha1::digest(data).into()
}
