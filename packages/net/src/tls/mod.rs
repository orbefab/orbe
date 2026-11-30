//! Local test-only CA, deterministic X.509 v3 leaf certificate builder, and the deterministic
//! TLS 1.2 server the router runs on port 443.

pub mod ca;
mod der;
pub(crate) mod server;

pub use ca::{
    LeafCerts, TEST_CA_CN, TEST_CA_DER, TEST_CA_MODULUS, TEST_CA_PEM, TEST_LEAF_MODULUS,
    ca_public_key, leaf_cert_der, leaf_cert_pem, leaf_private_key, leaf_public_key,
};
pub use server::{AlertLevel, MAX_PLAINTEXT, RSA_PKCS1_SHA256, SUITE, TlsAlert, X25519};

#[cfg(test)]
mod tests;
