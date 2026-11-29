//! Pure-Rust verification of `orbe-net`'s fixed local test CA and X.509 v3 DER leaf builder.

use std::sync::Arc;

use orbe_crypto::sha256::sha256;
use orbe_model::air::Channel;
use orbe_net::tls::ca::{
    PUBLIC_EXPONENT, TEST_CA_CN, TEST_CA_DER, TEST_CA_MODULUS, TEST_CA_PEM, TEST_LEAF_MODULUS,
    VALID_NOT_AFTER, VALID_NOT_BEFORE, ca_public_key, encode_cert_pem, leaf_cert_der,
    leaf_cert_pem, leaf_private_key, leaf_public_key,
};
use orbe_net::{Config, Mac, Network, Security};

/// One parsed DER TLV element, borrowing its full encoded slice (`raw`) and value slice (`val`).
struct Tlv<'a> {
    tag: u8,
    raw: &'a [u8],
    val: &'a [u8],
}

fn parse_tlv(input: &[u8]) -> (Tlv<'_>, &[u8]) {
    assert!(!input.is_empty(), "unexpected EOF in DER");
    let tag = input[0];
    assert!(input.len() >= 2, "missing DER length byte");
    let first_len = input[1];
    let (len, header_len) = if first_len < 0x80 {
        (usize::from(first_len), 2)
    } else {
        let count = usize::from(first_len & 0x7f);
        assert!(
            (1..=4).contains(&count),
            "invalid DER length-of-length {count}"
        );
        assert!(input.len() >= 2 + count, "truncated DER length");
        let mut len = 0usize;
        for &b in &input[2..2 + count] {
            len = (len << 8) | usize::from(b);
        }
        // Strict DER check: must use minimal length encoding.
        assert!(len >= 0x80, "non-minimal DER long length");
        assert!(input[2] != 0, "leading zero in DER length");
        (len, 2 + count)
    };
    let end = header_len + len;
    assert!(input.len() >= end, "truncated DER value");
    (
        Tlv {
            tag,
            raw: &input[..end],
            val: &input[header_len..end],
        },
        &input[end..],
    )
}

fn parse_all_tlvs(mut input: &[u8]) -> Vec<Tlv<'_>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let (tlv, rest) = parse_tlv(input);
        out.push(tlv);
        input = rest;
    }
    out
}

fn parse_positive_integer<'a>(tlv: &Tlv<'a>) -> &'a [u8] {
    assert_eq!(tlv.tag, 0x02, "expected INTEGER");
    assert!(!tlv.val.is_empty(), "empty INTEGER");
    if tlv.val.len() > 1 && tlv.val[0] == 0x00 {
        assert!(
            tlv.val[1] & 0x80 != 0,
            "non-minimal leading zero in DER INTEGER"
        );
        &tlv.val[1..]
    } else {
        assert!(tlv.val[0] & 0x80 == 0, "negative DER INTEGER");
        tlv.val
    }
}

fn parse_bit_string<'a>(tlv: &Tlv<'a>) -> (u8, &'a [u8]) {
    assert_eq!(tlv.tag, 0x03, "expected BIT STRING");
    assert!(!tlv.val.is_empty(), "empty BIT STRING");
    (tlv.val[0], &tlv.val[1..])
}

fn parse_cn(name_tlv: &Tlv<'_>) -> String {
    assert_eq!(name_tlv.tag, 0x30, "Name must be SEQUENCE");
    let rdns = parse_all_tlvs(name_tlv.val);
    assert_eq!(rdns.len(), 1);
    assert_eq!(rdns[0].tag, 0x31, "RDN must be SET");
    let atvs = parse_all_tlvs(rdns[0].val);
    assert_eq!(atvs.len(), 1);
    assert_eq!(atvs[0].tag, 0x30, "ATV must be SEQUENCE");
    let fields = parse_all_tlvs(atvs[0].val);
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].tag, 0x06);
    assert_eq!(fields[0].val, &[0x55, 0x04, 0x03]); // commonName
    assert_eq!(fields[1].tag, 0x0c); // UTF8String
    std::str::from_utf8(fields[1].val).unwrap().to_string()
}

fn parse_rsa_spki(spki: &Tlv<'_>) -> (Vec<u8>, Vec<u8>) {
    assert_eq!(spki.tag, 0x30);
    let parts = parse_all_tlvs(spki.val);
    assert_eq!(parts.len(), 2);
    // AlgorithmIdentifier: rsaEncryption + NULL
    let alg = parse_all_tlvs(parts[0].val);
    assert_eq!(alg.len(), 2);
    assert_eq!(alg[0].tag, 0x06);
    assert_eq!(
        alg[0].val,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01]
    );
    assert_eq!(alg[1].raw, &[0x05, 0x00]);
    // BIT STRING -> RSAPublicKey SEQUENCE { n, e }
    let (unused, bits) = parse_bit_string(&parts[1]);
    assert_eq!(unused, 0);
    let (pub_seq, rest) = parse_tlv(bits);
    assert!(rest.is_empty());
    assert_eq!(pub_seq.tag, 0x30);
    let nums = parse_all_tlvs(pub_seq.val);
    assert_eq!(nums.len(), 2);
    (
        parse_positive_integer(&nums[0]).to_vec(),
        parse_positive_integer(&nums[1]).to_vec(),
    )
}

#[test]
fn root_ca_cert_is_valid_x509_v3_and_self_signed() {
    assert_eq!(encode_cert_pem(TEST_CA_DER), TEST_CA_PEM);

    let (cert, rest) = parse_tlv(TEST_CA_DER);
    assert!(rest.is_empty(), "trailing bytes after CA cert");
    assert_eq!(cert.tag, 0x30);
    let outer = parse_all_tlvs(cert.val);
    assert_eq!(outer.len(), 3);
    let (tbs, sig_alg, sig_bits) = (&outer[0], &outer[1], &outer[2]);
    let (unused, sig) = parse_bit_string(sig_bits);
    assert_eq!(unused, 0);
    assert_eq!(sig.len(), 256);

    // Check TBSCertificate fields.
    let fields = parse_all_tlvs(tbs.val);
    assert_eq!(fields.len(), 8);
    // [0] EXPLICIT INTEGER 2 (v3)
    assert_eq!(fields[0].raw, &[0xa0, 0x03, 0x02, 0x01, 0x02]);
    // Signature algorithm inside TBS must match outer signatureAlgorithm (sha256WithRSAEncryption).
    assert_eq!(fields[2].raw, sig_alg.raw);
    assert_eq!(
        sig_alg.raw,
        &[
            0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05,
            0x00
        ]
    );
    // Issuer == Subject == CN=Orbe Test CA (DO NOT TRUST)
    assert_eq!(fields[3].raw, fields[5].raw);
    assert_eq!(parse_cn(&fields[3]), TEST_CA_CN);
    // Validity
    let validity = parse_all_tlvs(fields[4].val);
    assert_eq!(validity.len(), 2);
    assert_eq!(validity[0].tag, 0x17);
    assert_eq!(validity[0].val, VALID_NOT_BEFORE.as_bytes());
    assert_eq!(validity[1].tag, 0x17);
    assert_eq!(validity[1].val, VALID_NOT_AFTER.as_bytes());
    // SubjectPublicKeyInfo
    let (n, e) = parse_rsa_spki(&fields[6]);
    assert_eq!(n, TEST_CA_MODULUS);
    assert_eq!(e, PUBLIC_EXPONENT);

    // Self-signature verifies under the CA's own public key.
    assert!(ca_public_key().verify_pkcs1v15_sha256(tbs.raw, sig));
}

#[test]
fn leaf_cert_fields_match_spec_and_verify_against_ca() {
    let host = "api.orbe.test";
    let der = leaf_cert_der(host);
    // Deterministic across repeated calls.
    assert_eq!(der, leaf_cert_der(host));
    assert_eq!(encode_cert_pem(&der), leaf_cert_pem(host));

    let (ca_cert, _) = parse_tlv(TEST_CA_DER);
    let ca_tbs_fields = parse_all_tlvs(parse_all_tlvs(ca_cert.val)[0].val);
    let ca_subject_raw = ca_tbs_fields[5].raw;

    let (cert, rest) = parse_tlv(&der);
    assert!(rest.is_empty(), "trailing bytes after leaf cert");
    assert_eq!(cert.tag, 0x30);
    let outer = parse_all_tlvs(cert.val);
    assert_eq!(outer.len(), 3);
    let (tbs, sig_alg, sig_bits) = (&outer[0], &outer[1], &outer[2]);
    let (unused, sig) = parse_bit_string(sig_bits);
    assert_eq!(unused, 0);
    assert_eq!(sig.len(), 256);

    let fields = parse_all_tlvs(tbs.val);
    assert_eq!(fields.len(), 8);
    // Version v3
    assert_eq!(fields[0].raw, &[0xa0, 0x03, 0x02, 0x01, 0x02]);
    // Serial == SHA-256("orbe-test-leaf:" || host)[0..16] with bit 127 cleared.
    let mut want_serial = [0u8; 16];
    want_serial.copy_from_slice(&sha256(format!("orbe-test-leaf:{host}").as_bytes())[..16]);
    want_serial[0] &= 0x7f;
    let first_nz = want_serial
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(want_serial.len() - 1);
    assert_eq!(parse_positive_integer(&fields[1]), &want_serial[first_nz..]);

    // Signature algorithm == sha256WithRSAEncryption
    assert_eq!(fields[2].raw, sig_alg.raw);
    assert_eq!(
        sig_alg.raw,
        &[
            0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05,
            0x00
        ]
    );
    // Issuer matches CA subject byte-for-byte.
    assert_eq!(fields[3].raw, ca_subject_raw);
    // Validity 2020-01-01T00:00:00Z .. 2049-12-31T23:59:59Z
    let validity = parse_all_tlvs(fields[4].val);
    assert_eq!(validity.len(), 2);
    assert_eq!(validity[0].val, VALID_NOT_BEFORE.as_bytes());
    assert_eq!(validity[1].val, VALID_NOT_AFTER.as_bytes());
    // Subject CN=<host>
    assert_eq!(parse_cn(&fields[5]), host);
    // SubjectPublicKeyInfo == committed leaf key
    let (n, e) = parse_rsa_spki(&fields[6]);
    assert_eq!(n, TEST_LEAF_MODULUS);
    assert_eq!(e, PUBLIC_EXPONENT);

    // Extensions [3] EXPLICIT SEQUENCE OF Extension
    assert_eq!(fields[7].tag, 0xa3);
    let (ext_seq, rest) = parse_tlv(fields[7].val);
    assert!(rest.is_empty());
    assert_eq!(ext_seq.tag, 0x30);
    let exts = parse_all_tlvs(ext_seq.val);
    assert_eq!(exts.len(), 4);

    // 1. BasicConstraints: critical, CA=FALSE (empty SEQUENCE)
    let bc = parse_all_tlvs(exts[0].val);
    assert_eq!(bc.len(), 3);
    assert_eq!(bc[0].val, &[0x55, 0x1d, 0x13]);
    assert_eq!(bc[1].raw, &[0x01, 0x01, 0xff]);
    assert_eq!(bc[2].val, &[0x30, 0x00]);

    // 2. KeyUsage: critical, digitalSignature | keyEncipherment
    let ku = parse_all_tlvs(exts[1].val);
    assert_eq!(ku.len(), 3);
    assert_eq!(ku[0].val, &[0x55, 0x1d, 0x0f]);
    assert_eq!(ku[1].raw, &[0x01, 0x01, 0xff]);
    assert_eq!(ku[2].val, &[0x03, 0x02, 0x05, 0xa0]);

    // 3. ExtendedKeyUsage: non-critical, serverAuth (1.3.6.1.5.5.7.3.1)
    let eku = parse_all_tlvs(exts[2].val);
    assert_eq!(eku.len(), 2);
    assert_eq!(eku[0].val, &[0x55, 0x1d, 0x25]);
    assert_eq!(
        eku[1].val,
        &[
            0x30, 0x0a, 0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01
        ]
    );

    // 4. SubjectAltName: non-critical, dNSName = host
    let san = parse_all_tlvs(exts[3].val);
    assert_eq!(san.len(), 2);
    assert_eq!(san[0].val, &[0x55, 0x1d, 0x11]);
    let (san_seq, rest) = parse_tlv(san[1].val);
    assert!(rest.is_empty());
    assert_eq!(san_seq.tag, 0x30);
    let san_entries = parse_all_tlvs(san_seq.val);
    assert_eq!(san_entries.len(), 1);
    assert_eq!(san_entries[0].tag, 0x82); // [2] IMPLICIT IA5String (dNSName)
    assert_eq!(san_entries[0].val, host.as_bytes());

    // Leaf signature verifies against the CA public key, not the leaf's own key.
    assert!(ca_public_key().verify_pkcs1v15_sha256(tbs.raw, sig));
    assert!(!leaf_public_key().verify_pkcs1v15_sha256(tbs.raw, sig));

    // Tampering a byte in TBS invalidates the signature.
    let mut bad_tbs = tbs.raw.to_vec();
    bad_tbs[20] ^= 0x01;
    assert!(!ca_public_key().verify_pkcs1v15_sha256(&bad_tbs, sig));

    // Different hosts get distinct certificates and serial numbers.
    assert_ne!(der, leaf_cert_der("other.orbe.test"));

    // Leaf private key matches leaf public key (for TLS ServerKeyExchange signing).
    let transcript = b"tls-1.2-server-key-exchange-transcript";
    let ke_sig = leaf_private_key().sign_pkcs1v15_sha256(transcript);
    assert!(leaf_public_key().verify_pkcs1v15_sha256(transcript, &ke_sig));
}

#[test]
fn network_caches_leaf_certs_behind_arc_across_clones() {
    let config = Config::new(
        b"orbe-lab",
        Mac([0x02, 0x6f, 0x72, 0x62, 0x65, 0x01]),
        Channel::new(6).unwrap(),
        Security::Open,
    )
    .unwrap()
    .with_tls_hosts(["api.orbe.test", "API.ORBE.TEST", "sensor.orbe.test"]);

    assert_eq!(config.tls_certs().len(), 2);

    let net1 = Network::new(config);
    let net2 = net1.clone();

    let cert1 = net1.tls_certs().get("API.orbe.test").expect("cached cert");
    let cert2 = net2.tls_certs().get("api.orbe.test").expect("cached cert");
    assert!(
        Arc::ptr_eq(cert1, cert2),
        "cloned Network must share cached leaf cert Arc"
    );
    assert_eq!(cert1.as_ref(), leaf_cert_der("api.orbe.test").as_slice());
    assert!(net1.tls_certs().get("unknown.orbe.test").is_none());
}
