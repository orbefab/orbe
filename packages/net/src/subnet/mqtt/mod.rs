//! Deterministic built-in MQTT 3.1.1 broker (OASIS standard) running on the subnet's server-side
//! TCP stack.
//!
//! Supported packets: `CONNECT`/`CONNACK`, `PUBLISH` (QoS 0 and 1 with `PUBACK` and `RETAIN`),
//! `SUBSCRIBE`/`SUBACK` (exact, `+`, and `#` wildcards; granted QoS capped at 1),
//! `UNSUBSCRIBE`/`UNSUBACK`, `PINGREQ`/`PINGRESP`, and `DISCONNECT`, plus keepalive timeout at
//! 1.5x the client's keepalive interval and Last Will and Testament delivery on unclean disconnect.
//!
//! Session semantics: clean sessions only. A CONNECT with CleanSession 0 is refused, and every
//! `CONNACK` has `session_present` `0`. For QoS 1 broker-to-client
//! publishes, each unacknowledged Packet Identifier (`1..=65535`) is tracked until `PUBACK`
//! arrives so IDs are never reused while in flight; per MQTT 3.1.1 Section 4.4, unacknowledged
//! messages are not retransmitted within an active TCP connection (the subnet's TCP layer handles
//! transport retransmission) and are discarded when a clean-session client disconnects.
//!
//! Limits and disconnect reasons: each connection buffers at most 256 KiB of undecoded RX bytes
//! (`MAX_RX_BUFFER`; ESP32-S3 clients buffer whole messages in RAM, so firmware does not send
//! larger frames). Every ended session and every broker-initiated close emits
//! [`Event::MqttDisconn`] with a [`MqttDisconnReason`]: `disconnect`, `tcp_close`,
//! `protocol_error`, `packet_too_large`, `keep_alive_timeout`, `takeover`, or
//! `persistent_session`.

mod packet;
mod topic;

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use orbe_model::Time;

use super::tcp::{SegmentOut, Tcp, TcpId, TcpPeer};
use crate::{Event, Mac, MqttDisconnReason, PastEvent};

use packet::{
    CONNACK_ACCEPTED, CONNACK_IDENTIFIER_REJECTED, CONNACK_UNACCEPTABLE_PROTOCOL, ClientPacket,
    ConnectPacket, ParseOutcome, PublishPacket, Will, encode_connack, encode_pingresp,
    encode_puback, encode_publish, encode_suback, encode_unsuback, parse_packet,
};
pub(crate) use topic::is_valid_topic_name;
use topic::topic_matches;

/// Default MQTT over TCP port.
pub const MQTT_PORT: u16 = 1883;

/// Maximum buffered undecoded RX bytes per connection before closing (prevents unbounded growth
/// from an unclosed huge Remaining Length frame).
const MAX_RX_BUFFER: usize = 256 * 1024;

/// 1.5 seconds in picoseconds, multiplied by a client's keepalive seconds for `[MQTT-3.1.2-24]`.
const KEEPALIVE_UNIT_PS: u64 = 1_500_000_000_000;

/// Configuration for the built-in MQTT 3.1.1 broker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MqttConfig {
    /// TCP port the broker listens on (default [`MQTT_PORT`], 1883).
    pub port: u16,
    /// Optional hostname added to DNS (resolving to the router address).
    pub host: Option<String>,
    /// Initial retained messages populated at `t = 0`.
    pub retained: BTreeMap<String, Vec<u8>>,
}

impl Default for MqttConfig {
    fn default() -> MqttConfig {
        MqttConfig {
            port: MQTT_PORT,
            host: None,
            retained: BTreeMap::new(),
        }
    }
}

impl MqttConfig {
    /// A broker listening on port 1883 with no DNS alias and no initial retained messages.
    pub fn new() -> MqttConfig {
        MqttConfig::default()
    }

    /// Sets the DNS hostname that resolves to the router for this broker.
    pub fn with_host(mut self, host: impl Into<String>) -> MqttConfig {
        self.host = Some(host.into());
        self
    }

    /// Overrides the TCP listening port (default 1883).
    pub fn with_port(mut self, port: u16) -> MqttConfig {
        self.port = port;
        self
    }

    /// Adds an initial retained message at `t = 0`. Topics must be valid MQTT topic names
    /// (non-empty, without `+`, `#`, or `\0`) and payloads non-empty (`[MQTT-3.3.1-11]`).
    pub fn with_retained(
        mut self,
        topic: impl Into<String>,
        payload: impl Into<Vec<u8>>,
    ) -> MqttConfig {
        let topic = topic.into();
        let payload = payload.into();
        if is_valid_topic_name(&topic) && !payload.is_empty() {
            self.retained.insert(topic, payload);
        }
        self
    }
}

/// Error returned by [`crate::Network::mqtt_publish`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MqttPublishError {
    /// `at` was earlier than the network's [`crate::Network::reached`].
    PastEvent(PastEvent),
    /// The network has no MQTT broker configured.
    NotEnabled,
    /// The topic is empty or contains `+`, `#`, or `\0`.
    InvalidTopic,
}

/// Read-only snapshot of one connected MQTT client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MqttClientInfo {
    pub sta: Mac,
    pub client_id: String,
    pub subscriptions: Vec<(String, u8)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Retained {
    payload: Vec<u8>,
    qos: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MqttConn {
    id: TcpId,
    sta: Mac,
    rx_buf: Vec<u8>,
    connected: bool,
    client_id: String,
    keep_alive_secs: u16,
    keepalive_deadline: Option<Time>,
    will: Option<Will>,
    /// Active subscriptions (`topic_filter -> granted_qos`), sorted for determinism.
    subscriptions: BTreeMap<String, u8>,
    /// Next candidate Packet Identifier (`1..=65535`) for broker-to-client QoS 1 publishes.
    next_packet_id: u16,
    /// Unacknowledged broker-to-client QoS 1 Packet Identifiers (`[MQTT-2.3.1-2]`).
    in_flight_qos1: BTreeSet<u16>,
}

impl MqttConn {
    fn new(id: TcpId, peer: TcpPeer) -> MqttConn {
        MqttConn {
            id,
            sta: peer.sta,
            rx_buf: Vec::new(),
            connected: false,
            client_id: String::new(),
            keep_alive_secs: 0,
            keepalive_deadline: None,
            will: None,
            subscriptions: BTreeMap::new(),
            next_packet_id: 1,
            in_flight_qos1: BTreeSet::new(),
        }
    }

    fn refresh_keepalive(&mut self, at: Time) {
        self.keepalive_deadline = if self.keep_alive_secs == 0 {
            None
        } else {
            at.as_ps()
                .checked_add(u64::from(self.keep_alive_secs) * KEEPALIVE_UNIT_PS)
                .map(Time::from_ps)
        };
    }

    fn alloc_packet_id(&mut self) -> Option<u16> {
        for _ in 0..u16::MAX {
            let candidate = self.next_packet_id;
            self.next_packet_id = if candidate == u16::MAX {
                1
            } else {
                candidate + 1
            };
            if self.in_flight_qos1.insert(candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn matching_qos(&self, topic: &str) -> Option<u8> {
        self.subscriptions
            .iter()
            .filter(|(filter, _)| topic_matches(filter, topic))
            .map(|(_, &qos)| qos)
            .max()
    }
}

/// Mutable per-run state of the built-in MQTT 3.1.1 broker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Broker {
    port: u16,
    next_assigned_id: u64,
    conns: Vec<MqttConn>,
    retained: BTreeMap<String, Retained>,
    topics: BTreeMap<String, Vec<u8>>,
}

/// Borrowed transport and output buffers passed through broker handlers.
struct BrokerIo<'a> {
    at: Time,
    router: Ipv4Addr,
    tcp: &'a mut Tcp,
    segs: &'a mut Vec<SegmentOut>,
    rows: &'a mut Vec<Event>,
}

impl Broker {
    pub(crate) fn new(config: &MqttConfig) -> Broker {
        let mut retained = BTreeMap::new();
        let mut topics = BTreeMap::new();
        for (topic, payload) in &config.retained {
            if is_valid_topic_name(topic) && !payload.is_empty() {
                retained.insert(
                    topic.clone(),
                    Retained {
                        payload: payload.clone(),
                        qos: 0,
                    },
                );
                topics.insert(topic.clone(), payload.clone());
            }
        }
        Broker {
            port: config.port,
            next_assigned_id: 1,
            conns: Vec::new(),
            retained,
            topics,
        }
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) fn retained(&self, topic: &str) -> Option<&[u8]> {
        self.retained.get(topic).map(|r| r.payload.as_slice())
    }

    pub(crate) fn topic(&self, topic: &str) -> Option<&[u8]> {
        self.topics.get(topic).map(Vec::as_slice)
    }

    pub(crate) fn topics(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.topics
    }

    pub(crate) fn clients(&self) -> Vec<MqttClientInfo> {
        self.conns
            .iter()
            .filter(|c| c.connected)
            .map(|c| MqttClientInfo {
                sta: c.sta,
                client_id: c.client_id.clone(),
                subscriptions: c
                    .subscriptions
                    .iter()
                    .map(|(f, &q)| (f.clone(), q))
                    .collect(),
            })
            .collect()
    }

    /// Earliest pending keepalive timeout across all connected clients.
    pub(crate) fn next_deadline(&self) -> Option<Time> {
        self.conns.iter().filter_map(|c| c.keepalive_deadline).min()
    }

    /// Fires the earliest keepalive deadline at or before `at`, disconnecting that client
    /// uncleanly (publishing its Last Will if any).
    pub(crate) fn on_timeout(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        tcp: &mut Tcp,
        segs: &mut Vec<SegmentOut>,
        rows: &mut Vec<Event>,
    ) -> bool {
        let Some(id) = self
            .conns
            .iter()
            .filter_map(|c| c.keepalive_deadline.map(|d| (d, c.id)))
            .min_by_key(|&(d, _)| d)
            .filter(|&(d, _)| d <= at)
            .map(|(_, id)| id)
        else {
            return false;
        };
        let mut io = BrokerIo {
            at,
            router,
            tcp,
            segs,
            rows,
        };
        self.disconnect_unclean(&mut io, id, MqttDisconnReason::KeepAliveTimeout);
        true
    }

    /// Accepts newly established TCP connections on the MQTT port, drains and processes incoming
    /// bytes, and tears down any peer-closed or reset connections.
    pub(crate) fn poll(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        tcp: &mut Tcp,
        segs: &mut Vec<SegmentOut>,
        rows: &mut Vec<Event>,
    ) {
        let mut io = BrokerIo {
            at,
            router,
            tcp,
            segs,
            rows,
        };
        while let Some(id) = io.tcp.accept(self.port) {
            if let Some(peer) = io.tcp.peer(id) {
                self.conns.push(MqttConn::new(id, peer));
            }
        }

        // Snapshot IDs in deterministic connection order; handlers may close other connections
        // (e.g. duplicate ClientId takeover).
        let ids: Vec<TcpId> = self.conns.iter().map(|c| c.id).collect();
        for id in ids {
            if !self.has_conn(id) {
                continue;
            }
            // Refresh station MAC if updated by TCP, and drain all newly arrived in-order bytes.
            if let Some(peer) = io.tcp.peer(id)
                && let Some(conn) = self.conn_mut(id)
            {
                conn.sta = peer.sta;
            }
            let incoming = io.tcp.read(io.at, io.router, id, io.segs);
            if !incoming.is_empty() {
                let overflow = if let Some(conn) = self.conn_mut(id) {
                    if conn.rx_buf.len().saturating_add(incoming.len()) > MAX_RX_BUFFER {
                        true
                    } else {
                        conn.rx_buf.extend_from_slice(&incoming);
                        false
                    }
                } else {
                    false
                };
                if overflow {
                    self.disconnect_unclean(&mut io, id, MqttDisconnReason::PacketTooLarge);
                    continue;
                }
                self.drain_packets(&mut io, id);
            }

            // If still tracked, check whether TCP closed or peer sent FIN without DISCONNECT.
            if self.has_conn(id) && (!io.tcp.is_open(id) || io.tcp.peer_closed(id)) {
                self.disconnect_unclean(&mut io, id, MqttDisconnReason::TcpClose);
            }
        }
    }

    /// Injects a broker-originated PUBLISH at `at`, updating topic state (and retained state when
    /// `retain` is true) and delivering QoS 0 PUBLISH packets to matching connected subscribers.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn publish_from_broker(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        tcp: &mut Tcp,
        topic: &str,
        payload: &[u8],
        retain: bool,
        segs: &mut Vec<SegmentOut>,
        rows: &mut Vec<Event>,
    ) -> Result<(), MqttPublishError> {
        if !is_valid_topic_name(topic) {
            return Err(MqttPublishError::InvalidTopic);
        }
        let mut io = BrokerIo {
            at,
            router,
            tcp,
            segs,
            rows,
        };
        self.apply_publish(&mut io, None, topic, payload, 0, retain);
        Ok(())
    }

    fn drain_packets(&mut self, io: &mut BrokerIo<'_>, id: TcpId) {
        loop {
            let outcome = {
                let Some(conn) = self.conn(id) else {
                    return;
                };
                parse_packet(&conn.rx_buf)
            };
            match outcome {
                ParseOutcome::Incomplete => return,
                ParseOutcome::ProtocolError => {
                    self.disconnect_unclean(io, id, MqttDisconnReason::ProtocolError);
                    return;
                }
                ParseOutcome::Packet { packet, consumed } => {
                    if let Some(conn) = self.conn_mut(id) {
                        conn.rx_buf.drain(..consumed);
                    }
                    let keep_open = self.handle_packet(io, id, packet);
                    if !keep_open || !self.has_conn(id) {
                        return;
                    }
                }
            }
        }
    }

    /// Handles one decoded client packet. Returns `false` if the connection was closed.
    fn handle_packet(&mut self, io: &mut BrokerIo<'_>, id: TcpId, packet: ClientPacket) -> bool {
        let Some(connected) = self.conn(id).map(|c| c.connected) else {
            return false;
        };

        // First packet on a TCP connection MUST be CONNECT (`[MQTT-3.1.0-1]`).
        if !connected {
            return match packet {
                ClientPacket::Connect(connect) => {
                    self.handle_connect(io, id, connect);
                    true
                }
                ClientPacket::ConnectBadProtocolLevel => {
                    let resp = encode_connack(false, CONNACK_UNACCEPTABLE_PROTOCOL);
                    io.tcp.write(io.at, io.router, id, &resp, io.segs);
                    self.disconnect_unclean(io, id, MqttDisconnReason::ProtocolError);
                    false
                }
                ClientPacket::ConnectIdentifierRejected => {
                    let resp = encode_connack(false, CONNACK_IDENTIFIER_REJECTED);
                    io.tcp.write(io.at, io.router, id, &resp, io.segs);
                    self.disconnect_unclean(io, id, MqttDisconnReason::ProtocolError);
                    false
                }
                // The broker keeps no session across connections, so it refuses one that asks
                // for it rather than answer as a clean session the client did not ask for.
                // MQTT 3.1.1 has no CONNACK code for it, so it closes without one.
                ClientPacket::ConnectPersistentSession => {
                    self.disconnect_unclean(io, id, MqttDisconnReason::PersistentSession);
                    false
                }
                _ => {
                    self.disconnect_unclean(io, id, MqttDisconnReason::ProtocolError);
                    false
                }
            };
        }

        // Any valid packet from a connected client refreshes its keepalive timer (Section 3.1.2.10).
        if let Some(conn) = self.conn_mut(id) {
            conn.refresh_keepalive(io.at);
        }

        match packet {
            // A second CONNECT packet is a protocol violation (`[MQTT-3.1.0-2]`).
            ClientPacket::Connect(_)
            | ClientPacket::ConnectBadProtocolLevel
            | ClientPacket::ConnectIdentifierRejected
            | ClientPacket::ConnectPersistentSession => {
                self.disconnect_unclean(io, id, MqttDisconnReason::ProtocolError);
                false
            }
            ClientPacket::Publish(publish) => {
                self.handle_publish(io, id, publish);
                true
            }
            ClientPacket::PubAck { packet_id } => {
                if let Some(conn) = self.conn_mut(id) {
                    conn.in_flight_qos1.remove(&packet_id);
                }
                true
            }
            ClientPacket::Subscribe { packet_id, filters } => {
                self.handle_subscribe(io, id, packet_id, filters);
                true
            }
            ClientPacket::Unsubscribe { packet_id, filters } => {
                self.handle_unsubscribe(io, id, packet_id, filters);
                true
            }
            ClientPacket::PingReq => {
                if let Some(sta) = self.conn(id).map(|c| c.sta) {
                    let resp = encode_pingresp();
                    io.tcp.write(io.at, io.router, id, &resp, io.segs);
                    io.rows.push(Event::MqttPing { sta });
                }
                true
            }
            ClientPacket::Disconnect => {
                // Clean disconnect discards any registered Will without publishing (`[MQTT-3.14.4-3]`).
                if let Some(conn) = self.remove_conn(id) {
                    io.rows.push(Event::MqttDisconn {
                        sta: conn.sta,
                        reason: MqttDisconnReason::Disconnect,
                    });
                    io.tcp.close(io.at, io.router, id, io.segs);
                }
                false
            }
        }
    }

    fn handle_connect(&mut self, io: &mut BrokerIo<'_>, id: TcpId, connect: ConnectPacket) {
        let client_id = if connect.client_id.is_empty() {
            // `[MQTT-3.1.3-6]`: the id must be unique, so skip any a connected client chose.
            loop {
                let assigned = format!("orbe-client-{}", self.next_assigned_id);
                self.next_assigned_id += 1;
                if !self
                    .conns
                    .iter()
                    .any(|c| c.connected && c.client_id == assigned)
                {
                    break assigned;
                }
            }
        } else {
            connect.client_id
        };

        // `[MQTT-3.1.4-2]`: disconnect any existing client connected with the same ClientId.
        let duplicate = self
            .conns
            .iter()
            .find(|c| c.connected && c.id != id && c.client_id == client_id)
            .map(|c| c.id);
        if let Some(old_id) = duplicate {
            self.disconnect_unclean(io, old_id, MqttDisconnReason::Takeover);
        }

        let Some(conn) = self.conn_mut(id) else {
            return;
        };
        conn.connected = true;
        conn.client_id = client_id.clone();
        conn.keep_alive_secs = connect.keep_alive;
        conn.will = connect.will;
        conn.refresh_keepalive(io.at);
        let sta = conn.sta;

        // Clean-session semantics: no stored offline session, so session_present is always 0
        // (`[MQTT-3.2.2-1]`, `[MQTT-3.2.2-3]`).
        let resp = encode_connack(false, CONNACK_ACCEPTED);
        io.tcp.write(io.at, io.router, id, &resp, io.segs);
        io.rows.push(Event::MqttConn { sta, client_id });
    }

    fn handle_publish(&mut self, io: &mut BrokerIo<'_>, id: TcpId, publish: PublishPacket) {
        let Some(sta) = self.conn(id).map(|c| c.sta) else {
            return;
        };
        // Acknowledge QoS 1 publish first (`[MQTT-3.3.4-1]`).
        if publish.qos == 1
            && let Some(pid) = publish.packet_id
        {
            let ack = encode_puback(pid);
            io.tcp.write(io.at, io.router, id, &ack, io.segs);
        }
        self.apply_publish(
            io,
            Some(sta),
            &publish.topic,
            &publish.payload,
            publish.qos,
            publish.retain,
        );
    }

    fn handle_subscribe(
        &mut self,
        io: &mut BrokerIo<'_>,
        id: TcpId,
        packet_id: u16,
        filters: Vec<(String, u8)>,
    ) {
        let mut granted = Vec::with_capacity(filters.len());
        let Some(sta) = self.conn(id).map(|c| c.sta) else {
            return;
        };

        if let Some(conn) = self.conn_mut(id) {
            for (filter, req_qos) in &filters {
                // Downgrade QoS 2 requests to QoS 1 (`[MQTT-3.8.4-6]`).
                let qos = (*req_qos).min(1);
                conn.subscriptions.insert(filter.clone(), qos);
                granted.push(qos);
                io.rows.push(Event::MqttSub {
                    sta,
                    topic: filter.clone(),
                });
            }
        }

        if let Some(suback) = encode_suback(packet_id, &granted) {
            io.tcp.write(io.at, io.router, id, &suback, io.segs);
        }

        // Deliver matching retained messages with RETAIN = 1 (`[MQTT-3.3.1-6]`, `[MQTT-3.3.1-8]`),
        // re-delivering when an existing subscription is replaced (`[MQTT-3.8.4-3]`).
        let mut to_send: Vec<(String, Vec<u8>, u8)> = Vec::new();
        for ((filter, _), &granted_qos) in filters.iter().zip(&granted) {
            for (topic, retained) in &self.retained {
                if topic_matches(filter, topic) {
                    to_send.push((
                        topic.clone(),
                        retained.payload.clone(),
                        retained.qos.min(granted_qos),
                    ));
                }
            }
        }

        for (topic, payload, qos) in to_send {
            let pid = if qos > 0 {
                let Some(conn) = self.conn_mut(id) else {
                    break;
                };
                match conn.alloc_packet_id() {
                    Some(pid) => Some(pid),
                    None => continue,
                }
            } else {
                None
            };
            if let Some(encoded) = encode_publish(&topic, &payload, qos, true, false, pid) {
                io.tcp.write(io.at, io.router, id, &encoded, io.segs);
            }
        }
    }

    fn handle_unsubscribe(
        &mut self,
        io: &mut BrokerIo<'_>,
        id: TcpId,
        packet_id: u16,
        filters: Vec<String>,
    ) {
        if let Some(conn) = self.conn_mut(id) {
            let sta = conn.sta;
            for filter in filters {
                conn.subscriptions.remove(&filter);
                io.rows.push(Event::MqttUnsub { sta, topic: filter });
            }
        }
        let unsuback = encode_unsuback(packet_id);
        io.tcp.write(io.at, io.router, id, &unsuback, io.segs);
    }

    /// Updates retained and topic state, emits `Event::MqttPub`, and fans out the publish to all
    /// matching connected subscribers with `RETAIN = 0` (`[MQTT-3.3.1-9]`).
    fn apply_publish(
        &mut self,
        io: &mut BrokerIo<'_>,
        sta: Option<Mac>,
        topic: &str,
        payload: &[u8],
        pub_qos: u8,
        retain: bool,
    ) {
        self.topics.insert(topic.to_string(), payload.to_vec());
        if retain {
            if payload.is_empty() {
                // `[MQTT-3.3.1-10]` and `[MQTT-3.3.1-11]`.
                self.retained.remove(topic);
            } else {
                // `[MQTT-3.3.1-5]`.
                self.retained.insert(
                    topic.to_string(),
                    Retained {
                        payload: payload.to_vec(),
                        qos: pub_qos.min(1),
                    },
                );
            }
        }

        io.rows.push(Event::MqttPub {
            sta,
            topic: topic.to_string(),
            payload: payload.to_vec(),
            retain,
        });

        // Deliver once per matching client at `min(pub_qos, max_matching_sub_qos)` (`[MQTT-3.3.5-1]`).
        for conn in &mut self.conns {
            if !conn.connected {
                continue;
            }
            let Some(sub_qos) = conn.matching_qos(topic) else {
                continue;
            };
            let delivery_qos = pub_qos.min(sub_qos);
            let pid = if delivery_qos > 0 {
                match conn.alloc_packet_id() {
                    Some(pid) => Some(pid),
                    None => continue,
                }
            } else {
                None
            };
            if let Some(encoded) = encode_publish(topic, payload, delivery_qos, false, false, pid) {
                io.tcp.write(io.at, io.router, conn.id, &encoded, io.segs);
            }
        }
    }

    /// Tears down `id` without a clean MQTT DISCONNECT: publishes its Last Will if connected and
    /// registered (`[MQTT-3.1.2-8]`), emits `Event::MqttDisconn` with `reason`, and closes its TCP
    /// socket. A broker close before CONNECT emits the row too, so no rejection is silent; a
    /// client that closes TCP before CONNECT had no session and emits none.
    fn disconnect_unclean(&mut self, io: &mut BrokerIo<'_>, id: TcpId, reason: MqttDisconnReason) {
        let Some(conn) = self.remove_conn(id) else {
            return;
        };
        if io.tcp.is_open(id) {
            io.tcp.close(io.at, io.router, id, io.segs);
        }
        if conn.connected
            && let Some(will) = conn.will
        {
            self.apply_publish(
                io,
                Some(conn.sta),
                &will.topic,
                &will.payload,
                will.qos,
                will.retain,
            );
        }
        if conn.connected || reason != MqttDisconnReason::TcpClose {
            io.rows.push(Event::MqttDisconn {
                sta: conn.sta,
                reason,
            });
        }
    }

    fn has_conn(&self, id: TcpId) -> bool {
        self.conns.iter().any(|c| c.id == id)
    }

    fn conn(&self, id: TcpId) -> Option<&MqttConn> {
        self.conns.iter().find(|c| c.id == id)
    }

    fn conn_mut(&mut self, id: TcpId) -> Option<&mut MqttConn> {
        self.conns.iter_mut().find(|c| c.id == id)
    }

    fn remove_conn(&mut self, id: TcpId) -> Option<MqttConn> {
        let idx = self.conns.iter().position(|c| c.id == id)?;
        Some(self.conns.remove(idx))
    }
}
