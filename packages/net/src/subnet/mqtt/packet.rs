//! MQTT 3.1.1 control packet framing, decoding, and encoding (OASIS MQTT 3.1.1 Sections 2 & 3).

use super::topic::{is_valid_topic_filter, is_valid_topic_name};

/// Maximum Remaining Length permitted by MQTT 3.1.1 Section 2.2.3 (256 MiB - 1).
pub(crate) const MAX_REMAINING_LENGTH: usize = 268_435_455;

// Control packet types (Section 2.2.1).
const CONNECT: u8 = 1;
const CONNACK: u8 = 2;
const PUBLISH: u8 = 3;
const PUBACK: u8 = 4;
const SUBSCRIBE: u8 = 8;
const SUBACK: u8 = 9;
const UNSUBSCRIBE: u8 = 10;
const UNSUBACK: u8 = 11;
const PINGREQ: u8 = 12;
const PINGRESP: u8 = 13;
const DISCONNECT: u8 = 14;

/// CONNACK return codes (Section 3.2.2.3).
pub(crate) const CONNACK_ACCEPTED: u8 = 0x00;
pub(crate) const CONNACK_UNACCEPTABLE_PROTOCOL: u8 = 0x01;
pub(crate) const CONNACK_IDENTIFIER_REJECTED: u8 = 0x02;

/// Last Will and Testament message carried in CONNECT (Section 3.1.2.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Will {
    pub(crate) topic: String,
    pub(crate) payload: Vec<u8>,
    pub(crate) qos: u8,
    pub(crate) retain: bool,
}

/// Validated MQTT 3.1.1 CONNECT fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConnectPacket {
    pub(crate) client_id: String,
    pub(crate) keep_alive: u16,
    pub(crate) will: Option<Will>,
}

/// Validated MQTT 3.1.1 PUBLISH fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PublishPacket {
    pub(crate) topic: String,
    pub(crate) payload: Vec<u8>,
    pub(crate) qos: u8,
    pub(crate) retain: bool,
    pub(crate) packet_id: Option<u16>,
}

/// A decoded client-to-server MQTT 3.1.1 control packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClientPacket {
    Connect(ConnectPacket),
    /// CONNECT with protocol name `"MQTT"` and a protocol level other than 4 (`[MQTT-3.1.2-2]`).
    ConnectBadProtocolLevel,
    /// CONNECT with zero-length ClientId and CleanSession = 0 (`[MQTT-3.1.3-8]`).
    ConnectIdentifierRejected,
    /// CONNECT with a ClientId and CleanSession = 0, which asks for a session kept across
    /// connections (Section 3.1.2.4). The broker keeps none.
    ConnectPersistentSession,
    Publish(PublishPacket),
    PubAck {
        packet_id: u16,
    },
    Subscribe {
        packet_id: u16,
        filters: Vec<(String, u8)>,
    },
    Unsubscribe {
        packet_id: u16,
        filters: Vec<String>,
    },
    PingReq,
    Disconnect,
}

/// Result of attempting to parse one MQTT control packet from the front of a byte stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParseOutcome {
    /// More bytes are needed before the packet is complete.
    Incomplete,
    /// One complete packet was decoded, consuming `consumed` bytes.
    Packet {
        packet: ClientPacket,
        consumed: usize,
    },
    /// Malformed packet or protocol violation; the broker must close the TCP connection.
    ProtocolError,
}

/// Decodes an MQTT variable-length Remaining Length field (Section 2.2.3).
///
/// Returns `Ok(None)` when more bytes are needed, `Ok(Some((length, bytes_used)))` on success,
/// or `Err(())` when the 4th byte still sets the continuation bit.
pub(crate) fn decode_remaining_length(buf: &[u8]) -> Result<Option<(usize, usize)>, ()> {
    let mut value: usize = 0;
    let mut shift: u32 = 0;
    for (i, &byte) in buf.iter().enumerate() {
        value += usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(Some((value, i + 1)));
        }
        if i == 3 {
            return Err(());
        }
        shift += 7;
    }
    Ok(None)
}

/// Encodes `len` into the MQTT variable-length Remaining Length format (Section 2.2.3).
pub(crate) fn encode_remaining_length(mut len: usize, out: &mut Vec<u8>) -> Result<(), ()> {
    if len > MAX_REMAINING_LENGTH {
        return Err(());
    }
    loop {
        let mut byte = (len & 0x7f) as u8;
        len >>= 7;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            return Ok(());
        }
    }
}

/// Parses one client-to-server MQTT 3.1.1 packet from the front of `buf`.
pub(crate) fn parse_packet(buf: &[u8]) -> ParseOutcome {
    let Some(&byte0) = buf.first() else {
        return ParseOutcome::Incomplete;
    };
    let packet_type = byte0 >> 4;
    let flags = byte0 & 0x0f;

    // Validate fixed header type and flags before waiting on any payload bytes (`[MQTT-2.2.2-2]`).
    match packet_type {
        CONNECT | PUBACK | PINGREQ | DISCONNECT => {
            if flags != 0x00 {
                return ParseOutcome::ProtocolError;
            }
        }
        PUBLISH => {
            let dup = (flags & 0x08) != 0;
            let qos = (flags >> 1) & 0x03;
            // QoS 3 is malformed (`[MQTT-3.3.1-4]`); QoS 2 is unsupported/excluded;
            // DUP must be 0 when QoS is 0 (`[MQTT-3.3.1-2]`).
            if qos > 1 || (qos == 0 && dup) {
                return ParseOutcome::ProtocolError;
            }
        }
        SUBSCRIBE | UNSUBSCRIBE => {
            // `[MQTT-3.8.1-1]` and `[MQTT-3.10.1-1]`.
            if flags != 0x02 {
                return ParseOutcome::ProtocolError;
            }
        }
        // Reserved types (0, 15), server-to-client types (CONNACK, SUBACK, UNSUBACK, PINGRESP),
        // and QoS 2 types (PUBREC, PUBREL, PUBCOMP).
        _ => return ParseOutcome::ProtocolError,
    }

    let (rem_len, len_bytes) = match decode_remaining_length(&buf[1..]) {
        Ok(Some(v)) => v,
        Ok(None) => return ParseOutcome::Incomplete,
        Err(()) => return ParseOutcome::ProtocolError,
    };

    // Validate exact/minimum remaining lengths before waiting on body bytes.
    match packet_type {
        PUBACK if rem_len != 2 => return ParseOutcome::ProtocolError,
        PINGREQ | DISCONNECT if rem_len != 0 => return ParseOutcome::ProtocolError,
        SUBSCRIBE if rem_len < 6 => return ParseOutcome::ProtocolError,
        UNSUBSCRIBE if rem_len < 5 => return ParseOutcome::ProtocolError,
        _ => {}
    }

    let header_len = 1 + len_bytes;
    let Some(total_len) = header_len.checked_add(rem_len) else {
        return ParseOutcome::ProtocolError;
    };
    if buf.len() < total_len {
        return ParseOutcome::Incomplete;
    }

    let body = &buf[header_len..total_len];
    let parsed = match packet_type {
        CONNECT => parse_connect(body),
        PUBLISH => parse_publish(flags, body),
        PUBACK => parse_puback(body),
        SUBSCRIBE => parse_subscribe(body),
        UNSUBSCRIBE => parse_unsubscribe(body),
        PINGREQ => Ok(ClientPacket::PingReq),
        DISCONNECT => Ok(ClientPacket::Disconnect),
        _ => Err(()),
    };

    match parsed {
        Ok(packet) => ParseOutcome::Packet {
            packet,
            consumed: total_len,
        },
        Err(()) => ParseOutcome::ProtocolError,
    }
}

fn read_u8(cursor: &mut &[u8]) -> Result<u8, ()> {
    let (&byte, rest) = cursor.split_first().ok_or(())?;
    *cursor = rest;
    Ok(byte)
}

fn read_u16(cursor: &mut &[u8]) -> Result<u16, ()> {
    let (bytes, rest) = cursor.split_first_chunk::<2>().ok_or(())?;
    *cursor = rest;
    Ok(u16::from_be_bytes(*bytes))
}

fn read_bytes<'a>(cursor: &mut &'a [u8]) -> Result<&'a [u8], ()> {
    let len = usize::from(read_u16(cursor)?);
    if cursor.len() < len {
        return Err(());
    }
    let (slice, rest) = cursor.split_at(len);
    *cursor = rest;
    Ok(slice)
}

/// Reads an MQTT UTF-8 encoded string (Section 1.5.3): rejects invalid UTF-8 (`[MQTT-1.5.3-1]`)
/// and U+0000 (`[MQTT-1.5.3-2]`).
fn read_utf8<'a>(cursor: &mut &'a [u8]) -> Result<&'a str, ()> {
    let bytes = read_bytes(cursor)?;
    let s = std::str::from_utf8(bytes).map_err(|_| ())?;
    if s.contains('\0') {
        return Err(());
    }
    Ok(s)
}

fn parse_connect(mut body: &[u8]) -> Result<ClientPacket, ()> {
    // Protocol Name (`[MQTT-3.1.2-1]`).
    let proto_name = read_utf8(&mut body)?;
    if proto_name != "MQTT" {
        return Err(());
    }

    // Protocol Level (`[MQTT-3.1.2-2]`): check before parsing 3.1.1-specific fields so an MQTT 5
    // or 3.1 packet still receives CONNACK 0x01 rather than a payload parse error.
    let proto_level = read_u8(&mut body)?;
    if proto_level != 4 {
        return Ok(ClientPacket::ConnectBadProtocolLevel);
    }

    // Connect Flags (Section 3.1.2.3).
    let flags = read_u8(&mut body)?;
    // Reserved bit 0 must be 0 (`[MQTT-3.1.2-3]`).
    if flags & 0x01 != 0 {
        return Err(());
    }
    let clean_session = (flags & 0x02) != 0;
    let will_flag = (flags & 0x04) != 0;
    let will_qos = (flags >> 3) & 0x03;
    let will_retain = (flags & 0x20) != 0;
    let password_flag = (flags & 0x40) != 0;
    let username_flag = (flags & 0x80) != 0;

    if !will_flag && (will_qos != 0 || will_retain) {
        // `[MQTT-3.1.2-11]` and `[MQTT-3.1.2-13]`.
        return Err(());
    }
    if will_flag && will_qos > 1 {
        // `[MQTT-3.1.2-12]` (value 3 is invalid; QoS 2 is excluded).
        return Err(());
    }
    if !username_flag && password_flag {
        // `[MQTT-3.1.2-22]`.
        return Err(());
    }

    let keep_alive = read_u16(&mut body)?;
    let client_id = read_utf8(&mut body)?;

    let will = if will_flag {
        let topic = read_utf8(&mut body)?;
        if !is_valid_topic_name(topic) {
            return Err(());
        }
        let payload = read_bytes(&mut body)?.to_vec();
        Some(Will {
            topic: topic.to_string(),
            payload,
            qos: will_qos,
            retain: will_retain,
        })
    } else {
        None
    };

    if username_flag {
        let _username = read_utf8(&mut body)?;
    }
    if password_flag {
        let _password = read_bytes(&mut body)?;
    }
    if !body.is_empty() {
        return Err(());
    }

    // `[MQTT-3.1.3-7]` and `[MQTT-3.1.3-8]`.
    if client_id.is_empty() && !clean_session {
        return Ok(ClientPacket::ConnectIdentifierRejected);
    }
    if !clean_session {
        return Ok(ClientPacket::ConnectPersistentSession);
    }

    Ok(ClientPacket::Connect(ConnectPacket {
        client_id: client_id.to_string(),
        keep_alive,
        will,
    }))
}

fn parse_publish(flags: u8, mut body: &[u8]) -> Result<ClientPacket, ()> {
    let qos = (flags >> 1) & 0x03;
    let retain = (flags & 0x01) != 0;

    let topic = read_utf8(&mut body)?;
    if !is_valid_topic_name(topic) {
        return Err(());
    }

    let packet_id = if qos > 0 {
        let id = read_u16(&mut body)?;
        if id == 0 {
            // `[MQTT-2.3.1-1]`.
            return Err(());
        }
        Some(id)
    } else {
        None
    };

    Ok(ClientPacket::Publish(PublishPacket {
        topic: topic.to_string(),
        payload: body.to_vec(),
        qos,
        retain,
        packet_id,
    }))
}

fn parse_puback(mut body: &[u8]) -> Result<ClientPacket, ()> {
    let packet_id = read_u16(&mut body)?;
    if packet_id == 0 || !body.is_empty() {
        return Err(());
    }
    Ok(ClientPacket::PubAck { packet_id })
}

fn parse_subscribe(mut body: &[u8]) -> Result<ClientPacket, ()> {
    let packet_id = read_u16(&mut body)?;
    if packet_id == 0 {
        return Err(());
    }
    let mut filters = Vec::new();
    while !body.is_empty() {
        let filter = read_utf8(&mut body)?;
        if !is_valid_topic_filter(filter) {
            return Err(());
        }
        let req_qos = read_u8(&mut body)?;
        // Upper 6 bits must be 0 (`[MQTT-3.8-4]`) and QoS must be 0, 1, or 2.
        if req_qos > 2 {
            return Err(());
        }
        filters.push((filter.to_string(), req_qos));
    }
    // `[MQTT-3.8.3-3]`.
    if filters.is_empty() {
        return Err(());
    }
    Ok(ClientPacket::Subscribe { packet_id, filters })
}

fn parse_unsubscribe(mut body: &[u8]) -> Result<ClientPacket, ()> {
    let packet_id = read_u16(&mut body)?;
    if packet_id == 0 {
        return Err(());
    }
    let mut filters = Vec::new();
    while !body.is_empty() {
        let filter = read_utf8(&mut body)?;
        if !is_valid_topic_filter(filter) {
            return Err(());
        }
        filters.push(filter.to_string());
    }
    // `[MQTT-3.10.3-2]`.
    if filters.is_empty() {
        return Err(());
    }
    Ok(ClientPacket::Unsubscribe { packet_id, filters })
}

pub(crate) fn encode_connack(session_present: bool, return_code: u8) -> [u8; 4] {
    let ack_flags = u8::from(session_present && return_code == CONNACK_ACCEPTED);
    [CONNACK << 4, 0x02, ack_flags, return_code]
}

pub(crate) fn encode_publish(
    topic: &str,
    payload: &[u8],
    qos: u8,
    retain: bool,
    dup: bool,
    packet_id: Option<u16>,
) -> Option<Vec<u8>> {
    debug_assert!(qos <= 1);
    debug_assert!(qos == 0 || packet_id.is_some_and(|id| id != 0));
    let topic_bytes = topic.as_bytes();
    let topic_len = u16::try_from(topic_bytes.len()).ok()?;
    let id_len = if qos > 0 { 2 } else { 0 };
    let rem_len = 2usize
        .checked_add(topic_bytes.len())?
        .checked_add(id_len)?
        .checked_add(payload.len())?;
    if rem_len > MAX_REMAINING_LENGTH {
        return None;
    }
    let flags = (u8::from(dup && qos > 0) << 3) | ((qos & 0x03) << 1) | u8::from(retain);
    let mut out = Vec::with_capacity(5 + rem_len);
    out.push((PUBLISH << 4) | flags);
    encode_remaining_length(rem_len, &mut out).ok()?;
    out.extend(topic_len.to_be_bytes());
    out.extend(topic_bytes);
    if qos > 0 {
        let id = packet_id?;
        out.extend(id.to_be_bytes());
    }
    out.extend(payload);
    Some(out)
}

pub(crate) fn encode_puback(packet_id: u16) -> [u8; 4] {
    let [hi, lo] = packet_id.to_be_bytes();
    [PUBACK << 4, 0x02, hi, lo]
}

pub(crate) fn encode_suback(packet_id: u16, return_codes: &[u8]) -> Option<Vec<u8>> {
    let rem_len = 2usize.checked_add(return_codes.len())?;
    let mut out = Vec::with_capacity(5 + rem_len);
    out.push(SUBACK << 4);
    encode_remaining_length(rem_len, &mut out).ok()?;
    out.extend(packet_id.to_be_bytes());
    out.extend(return_codes);
    Some(out)
}

pub(crate) fn encode_unsuback(packet_id: u16) -> [u8; 4] {
    let [hi, lo] = packet_id.to_be_bytes();
    [UNSUBACK << 4, 0x02, hi, lo]
}

pub(crate) fn encode_pingresp() -> [u8; 2] {
    [PINGRESP << 4, 0x00]
}

#[cfg(test)]
mod tests {
    use super::*;

    // OASIS MQTT 3.1.1 Section 2.2.3 Table 2.4 boundary values.
    #[test]
    fn remaining_length_round_trips_every_spec_boundary() {
        let table: &[(usize, &[u8])] = &[
            (0, &[0x00]),
            (127, &[0x7f]),
            (128, &[0x80, 0x01]),
            (16_383, &[0xff, 0x7f]),
            (16_384, &[0x80, 0x80, 0x01]),
            (2_097_151, &[0xff, 0xff, 0x7f]),
            (2_097_152, &[0x80, 0x80, 0x80, 0x01]),
            (MAX_REMAINING_LENGTH, &[0xff, 0xff, 0xff, 0x7f]),
        ];
        for &(val, want) in table {
            let mut enc = Vec::new();
            encode_remaining_length(val, &mut enc).unwrap();
            assert_eq!(enc.as_slice(), want, "encode {val}");
            assert_eq!(
                decode_remaining_length(&enc),
                Ok(Some((val, want.len()))),
                "decode {val}"
            );
            // Every strict prefix is incomplete.
            for cut in 0..want.len() {
                assert_eq!(decode_remaining_length(&want[..cut]), Ok(None));
            }
        }
        // Past spec limit fails to encode, and 5-byte varint fails to decode.
        assert_eq!(
            encode_remaining_length(MAX_REMAINING_LENGTH + 1, &mut Vec::new()),
            Err(())
        );
        assert_eq!(
            decode_remaining_length(&[0x80, 0x80, 0x80, 0x80, 0x01]),
            Err(())
        );
        assert_eq!(decode_remaining_length(&[0xff, 0xff, 0xff, 0x80]), Err(()));
    }

    #[test]
    fn connect_bad_protocol_level_returns_refusal_even_with_mqtt5_tail() {
        // MQTT 5.0 CONNECT has properties after keepalive; protocol level check must fire first.
        let pkt = [
            0x10, 0x0f, // CONNECT, rem_len = 15
            0x00, 0x04, b'M', b'Q', b'T', b'T', // protocol name
            0x05, // protocol level 5
            0x02, // clean start
            0x00, 0x3c, // keepalive 60
            0x00, // MQTT 5 properties len 0
            0x00, 0x02, b'c', b'1', // client id
        ];
        assert_eq!(
            parse_packet(&pkt),
            ParseOutcome::Packet {
                packet: ClientPacket::ConnectBadProtocolLevel,
                consumed: pkt.len(),
            }
        );
    }

    #[test]
    fn encode_connack_never_sets_session_present_on_nonzero_return_code() {
        assert_eq!(encode_connack(false, CONNACK_ACCEPTED), [0x20, 0x02, 0, 0]);
        assert_eq!(encode_connack(true, CONNACK_ACCEPTED), [0x20, 0x02, 1, 0]);
        assert_eq!(
            encode_connack(true, CONNACK_UNACCEPTABLE_PROTOCOL),
            [0x20, 0x02, 0, 1]
        );
        assert_eq!(
            encode_connack(true, CONNACK_IDENTIFIER_REJECTED),
            [0x20, 0x02, 0, 2]
        );
    }
}
