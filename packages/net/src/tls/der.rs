//! Minimal ASN.1 DER encoder and PEM encoder for X.509 v3 certificates (ITU-T X.690 / RFC 5280).

const TAG_BOOLEAN: u8 = 0x01;
const TAG_INTEGER: u8 = 0x02;
const TAG_BIT_STRING: u8 = 0x03;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_NULL: u8 = 0x05;
const TAG_OID: u8 = 0x06;
const TAG_UTF8_STRING: u8 = 0x0c;
const TAG_UTC_TIME: u8 = 0x17;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_SET: u8 = 0x31;

/// Encodes an ASN.1 DER TLV with definite-form length.
pub(crate) fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + 5 + content.len());
    out.push(tag);
    push_length(&mut out, content.len());
    out.extend_from_slice(content);
    out
}

fn push_length(out: &mut Vec<u8>, len: usize) {
    if len < 0x80 {
        out.push(len as u8);
    } else if len <= 0xff {
        out.push(0x81);
        out.push(len as u8);
    } else if len <= 0xffff {
        out.push(0x82);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else if len <= 0xff_ffff {
        out.push(0x83);
        let b = (len as u32).to_be_bytes();
        out.extend_from_slice(&b[1..]);
    } else {
        out.push(0x84);
        let len = u32::try_from(len).expect("DER length fits in u32");
        out.extend_from_slice(&len.to_be_bytes());
    }
}

pub(crate) fn sequence(parts: &[&[u8]]) -> Vec<u8> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let mut body = Vec::with_capacity(total);
    for part in parts {
        body.extend_from_slice(part);
    }
    tlv(TAG_SEQUENCE, &body)
}

pub(crate) fn set(parts: &[&[u8]]) -> Vec<u8> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let mut body = Vec::with_capacity(total);
    for part in parts {
        body.extend_from_slice(part);
    }
    tlv(TAG_SET, &body)
}

pub(crate) fn boolean(value: bool) -> Vec<u8> {
    tlv(TAG_BOOLEAN, &[if value { 0xff } else { 0x00 }])
}

/// Encodes a non-negative big-endian integer in minimal two's-complement DER form (X.690 §8.3).
pub(crate) fn integer_unsigned(be_bytes: &[u8]) -> Vec<u8> {
    let first = be_bytes
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(be_bytes.len());
    let trimmed = &be_bytes[first..];
    if trimmed.is_empty() {
        return tlv(TAG_INTEGER, &[0x00]);
    }
    if trimmed[0] & 0x80 != 0 {
        let mut body = Vec::with_capacity(trimmed.len() + 1);
        body.push(0x00);
        body.extend_from_slice(trimmed);
        tlv(TAG_INTEGER, &body)
    } else {
        tlv(TAG_INTEGER, trimmed)
    }
}

pub(crate) fn integer_u8(value: u8) -> Vec<u8> {
    integer_unsigned(&[value])
}

pub(crate) fn bit_string(unused_bits: u8, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(bytes.len() + 1);
    body.push(unused_bits);
    body.extend_from_slice(bytes);
    tlv(TAG_BIT_STRING, &body)
}

pub(crate) fn octet_string(bytes: &[u8]) -> Vec<u8> {
    tlv(TAG_OCTET_STRING, bytes)
}

pub(crate) fn null() -> Vec<u8> {
    vec![TAG_NULL, 0x00]
}

pub(crate) fn oid(encoded_body: &[u8]) -> Vec<u8> {
    tlv(TAG_OID, encoded_body)
}

pub(crate) fn utf8_string(s: &str) -> Vec<u8> {
    tlv(TAG_UTF8_STRING, s.as_bytes())
}

pub(crate) fn utc_time(s: &str) -> Vec<u8> {
    tlv(TAG_UTC_TIME, s.as_bytes())
}

pub(crate) fn context_explicit(tag_num: u8, inner: &[u8]) -> Vec<u8> {
    tlv(0xa0 | tag_num, inner)
}

pub(crate) fn context_implicit_primitive(tag_num: u8, bytes: &[u8]) -> Vec<u8> {
    tlv(0x80 | tag_num, bytes)
}

/// Encodes `der` as PEM with 64-character base64 lines and a trailing newline.
pub(crate) fn pem_encode(label: &str, der: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
    for chunk in der.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        b64.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        b64.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            b64.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            b64.push('=');
        }
        if chunk.len() > 2 {
            b64.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            b64.push('=');
        }
    }

    let mut out = String::new();
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).expect("ASCII base64"));
        out.push('\n');
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
    out
}
