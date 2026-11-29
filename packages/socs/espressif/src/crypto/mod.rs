//! Chip-agnostic cryptographic primitives shared across Espressif SoCs.
//!
//! These modules implement the pure mathematical operations for SHA-2 (FIPS 180-4), independent
//! of any chip's register map or DMA controller. AES, SHA-1 and RSA Montgomery arithmetic live
//! in `orbe-crypto`.

pub(crate) mod sha;
