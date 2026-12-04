//! Bytes no run writes, such as the mask ROM and the flash image it boots from.

use std::fmt;
use std::hash::Hasher as _;
use std::ops::Deref;
use std::sync::Arc;

/// Bytes no run writes, behind an `Arc` every copy of the chip shares. Its Debug text gives
/// their length and a hash of them, not each byte, which would make up most of a chip's.
#[derive(Clone)]
pub(crate) struct Fixed(Arc<[u8]>);

impl Deref for Fixed {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl From<Arc<[u8]>> for Fixed {
    fn from(bytes: Arc<[u8]>) -> Fixed {
        Fixed(bytes)
    }
}

impl From<Vec<u8>> for Fixed {
    fn from(bytes: Vec<u8>) -> Fixed {
        Fixed(bytes.into())
    }
}

impl fmt::Debug for Fixed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut hash = std::hash::DefaultHasher::new();
        hash.write(&self.0);
        f.debug_struct("Fixed")
            .field("len", &self.0.len())
            .field("hash", &format_args!("{:016x}", hash.finish()))
            .finish()
    }
}
