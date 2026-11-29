//! Local test-only CA and deterministic X.509 v3 leaf certificate builder for closed-world TLS
//! simulation.

pub mod ca;
mod der;

pub use ca::{
    LeafCerts, TEST_CA_CN, TEST_CA_DER, TEST_CA_MODULUS, TEST_CA_PEM, TEST_LEAF_MODULUS,
    ca_public_key, leaf_cert_der, leaf_cert_pem, leaf_private_key, leaf_public_key,
};
