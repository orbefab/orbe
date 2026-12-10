//! The CCMP additional authenticated data and nonce (IEEE 802.11-2020 12.5.3.3.3 and
//! 12.5.3.3.4). CCM itself is [`crate::ccm`].

/// A Data frame (9.2.4.1.3).
const DATA: u8 = 2;
const TO_DS: u8 = 0x01;
const FROM_DS: u8 = 0x02;
/// The Order bit. A QoS frame clears it in the AAD.
const ORDER: u8 = 0x80;

/// The AAD and the nonce of a Data frame's MAC header.
///
/// `pn` is PN0 first, the order the CCMP header stores. `spp` keeps the A-MSDU Present bit of
/// a QoS frame. The frame is QoS only when its type is Data and the QoS bit is set. The AAD
/// keeps Frame Control with the subtype's low bits, Retry, Power Management and More Data
/// cleared and Protected set, then the addresses, the fragment number, and the TID.
pub fn aad_and_nonce(header: &[u8], pn: [u8; 6], spp: bool) -> (Vec<u8>, [u8; 13]) {
    let qos = (header[0] >> 2) & 3 == DATA && header[0] & 0x80 != 0;
    let four = header[1] & (TO_DS | FROM_DS) == TO_DS | FROM_DS;
    let mut aad = Vec::with_capacity(30);
    aad.push(header[0] & 0x8f);
    let mut flags = (header[1] & !0x38) | 0x40;
    if qos {
        flags &= !ORDER;
    }
    aad.push(flags);
    aad.extend(&header[4..22]);
    aad.extend([header[22] & 0x0f, 0]);
    // The QoS Control sits at a fixed offset, so a byte past the MAC header cannot move the TID.
    let mut at = 24;
    if four {
        aad.extend(&header[24..30]);
        at = 30;
    }
    let tid = if qos { header[at] & 0x0f } else { 0 };
    if qos {
        let amsdu = if spp { header[at] & 0x80 } else { 0 };
        aad.extend([tid | amsdu, 0]);
    }
    let mut nonce = [0; 13];
    nonce[0] = tid;
    nonce[1..7].copy_from_slice(&header[10..16]);
    for (k, octet) in pn.iter().rev().enumerate() {
        nonce[7 + k] = *octet;
    }
    (aad, nonce)
}
