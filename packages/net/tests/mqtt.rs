//! Integration tests for the built-in deterministic MQTT 3.1.1 broker over 802.11 + IPv4 + TCP:
//! every control packet type, CONNACK return codes, QoS 0/1 with PUBACK and packet-id tracking,
//! wildcards (`+`, `#`, `$`), retained delivery and clearing, keepalive 1.5x expiry, Last Will on
//! unclean drop vs clean DISCONNECT, malformed/truncated fuzzing, and split + clone-rewind
//! byte-for-byte determinism.

mod common;

use common::lan::{self, LEASE, ROUTER, TCP_ACK, TCP_FIN, TCP_PSH, TCP_RST, TCP_SYN, TcpSegment};
use common::{
    ANONCE, Air, BSSID, PASSPHRASE, Rng, STA, Script, Seen, Supplicant, clear, data_sent, ms,
};
use orbe_model::Time;
use orbe_net::{Config, MQTT_PORT, MqttConfig, MqttPublishError, Network, Security};

fn mqtt_net(mqtt: MqttConfig) -> Network {
    let cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_mqtt(mqtt)
        .unwrap();
    Network::new(cfg)
}

#[allow(clippy::too_many_arguments)]
fn sta_tcp(
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    wnd: u16,
    mss: Option<u16>,
    payload: &[u8],
) -> Vec<u8> {
    clear(
        STA,
        BSSID,
        &lan::tcp(
            LEASE, sport, ROUTER, dport, seq, ack, flags, wnd, mss, payload,
        ),
    )
}

fn sent_tcp(air: &Air) -> Vec<(Time, TcpSegment)> {
    data_sent(air)
        .into_iter()
        .filter(|f| {
            let msdu = &f.mpdu[24..];
            msdu.len() >= 28 && msdu[6..8] == [0x08, 0x00] && msdu[8 + 9] == 6
        })
        .map(|f| (f.start, lan::read_tcp(&f.mpdu[24..])))
        .collect()
}

fn run_step(net: &mut Network, air: &mut Air, until: Time) {
    while let Some(stop) = net.run_until(until) {
        net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
        if stop.record {
            let mut aired = None;
            net.take_aired(|f| aired = Some(f));
            if let Some(frame) = aired {
                let ack = if frame.mpdu[4..10] == STA.0 {
                    orbe_model::air::Ack::Acked
                } else {
                    orbe_model::air::Ack::None
                };
                net.acked(stop.at, ack);
                net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
                air.seen.push(Seen::Aired(frame, ack));
            }
        }
    }
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
}

fn deliver_at(net: &mut Network, air: &mut Air, at: Time, mpdu: Vec<u8>) {
    run_step(net, air, at);
    let frame = common::from_station(at, &mpdu);
    let ack = net.hear(at, &frame, common::SIGNAL);
    net.take_rows(|r| air.seen.push(Seen::Row(r.json())));
    air.seen.push(Seen::Heard(at, ack));
}

fn join_open(net: &mut Network, air: &mut Air) {
    deliver_at(net, air, ms(10.0), common::auth(0, 1));
    deliver_at(net, air, ms(11.0), common::assoc(common::SSID, None));
    run_step(net, air, ms(20.0));
}

/// Minimal test TCP client over the 802.11 air to port 1883.
struct MqttClient {
    sport: u16,
    cli_seq: u32,
    srv_seq: u32,
    seen_idx: usize,
    got_fin: bool,
}

impl MqttClient {
    fn open(net: &mut Network, air: &mut Air, at: Time, sport: u16, cli_isn: u32) -> MqttClient {
        let prev = sent_tcp(air).len();
        deliver_at(
            net,
            air,
            at,
            sta_tcp(sport, MQTT_PORT, cli_isn, 0, TCP_SYN, 5760, Some(1436), &[]),
        );
        let t_syn_ack = Time::from_ps(at.as_ps() + 5_000_000_000);
        run_step(net, air, t_syn_ack);
        let sa = sent_tcp(air)[prev..]
            .iter()
            .find(|(_, s)| s.dport == sport && s.flags == TCP_SYN | TCP_ACK)
            .expect("SYN+ACK")
            .1
            .clone();
        let cli_seq = cli_isn.wrapping_add(1);
        let srv_seq = sa.seq.wrapping_add(1);
        deliver_at(
            net,
            air,
            t_syn_ack,
            sta_tcp(sport, MQTT_PORT, cli_seq, srv_seq, TCP_ACK, 5760, None, &[]),
        );
        MqttClient {
            sport,
            cli_seq,
            srv_seq,
            seen_idx: sent_tcp(air).len(),
            got_fin: false,
        }
    }

    fn send(&mut self, net: &mut Network, air: &mut Air, at: Time, bytes: &[u8]) {
        deliver_at(
            net,
            air,
            at,
            sta_tcp(
                self.sport,
                MQTT_PORT,
                self.cli_seq,
                self.srv_seq,
                TCP_PSH | TCP_ACK,
                5760,
                None,
                bytes,
            ),
        );
        self.cli_seq = self.cli_seq.wrapping_add(bytes.len() as u32);
    }

    fn send_fin(&mut self, net: &mut Network, air: &mut Air, at: Time) {
        deliver_at(
            net,
            air,
            at,
            sta_tcp(
                self.sport,
                MQTT_PORT,
                self.cli_seq,
                self.srv_seq,
                TCP_FIN | TCP_ACK,
                5760,
                None,
                &[],
            ),
        );
        self.cli_seq = self.cli_seq.wrapping_add(1);
    }

    fn send_rst(&mut self, net: &mut Network, air: &mut Air, at: Time) {
        deliver_at(
            net,
            air,
            at,
            sta_tcp(
                self.sport,
                MQTT_PORT,
                self.cli_seq,
                self.srv_seq,
                TCP_RST | TCP_ACK,
                0,
                None,
                &[],
            ),
        );
    }

    /// Collects any new server payload bytes for this client's port, advances `srv_seq`,
    /// records whether the server sent FIN, and sends a TCP ACK so the server clears RTO.
    fn drain(&mut self, net: &mut Network, air: &mut Air, at: Time) -> Vec<u8> {
        run_step(net, air, at);
        let all = sent_tcp(air);
        let mut out = Vec::new();
        let mut need_ack = false;
        for (_, seg) in &all[self.seen_idx..] {
            if seg.dport != self.sport {
                continue;
            }
            if !seg.payload.is_empty() && seg.seq == self.srv_seq {
                out.extend_from_slice(&seg.payload);
                self.srv_seq = self.srv_seq.wrapping_add(seg.payload.len() as u32);
                need_ack = true;
            }
            if seg.flags & TCP_FIN != 0 {
                let fin_seq = seg.seq.wrapping_add(seg.payload.len() as u32);
                if fin_seq == self.srv_seq {
                    self.srv_seq = self.srv_seq.wrapping_add(1);
                    self.got_fin = true;
                    need_ack = true;
                }
            }
        }
        self.seen_idx = all.len();
        if need_ack {
            deliver_at(
                net,
                air,
                at,
                sta_tcp(
                    self.sport,
                    MQTT_PORT,
                    self.cli_seq,
                    self.srv_seq,
                    TCP_ACK,
                    5760,
                    None,
                    &[],
                ),
            );
        }
        out
    }
}

// --- Wire packet builders for tests ---

fn encode_varint(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = (len & 0x7f) as u8;
        len >>= 7;
        if len > 0 {
            b |= 0x80;
        }
        out.push(b);
        if len == 0 {
            break;
        }
    }
}

fn push_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u16).to_be_bytes());
    out.extend_from_slice(s);
}

fn frame(byte0: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![byte0];
    encode_varint(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

fn pkt_connect(
    client_id: &str,
    clean_session: bool,
    keep_alive: u16,
    will: Option<(&str, &[u8], u8, bool)>,
    auth: Option<(&str, Option<&[u8]>)>,
) -> Vec<u8> {
    let mut flags = u8::from(clean_session) << 1;
    if let Some((_, _, qos, retain)) = will {
        flags |= 0x04 | ((qos & 0x03) << 3) | (u8::from(retain) << 5);
    }
    if let Some((_, pass)) = auth {
        flags |= 0x80;
        if pass.is_some() {
            flags |= 0x40;
        }
    }
    let mut body = Vec::new();
    push_str(&mut body, b"MQTT");
    body.push(4);
    body.push(flags);
    body.extend(keep_alive.to_be_bytes());
    push_str(&mut body, client_id.as_bytes());
    if let Some((topic, msg, _, _)) = will {
        push_str(&mut body, topic.as_bytes());
        push_str(&mut body, msg);
    }
    if let Some((user, pass)) = auth {
        push_str(&mut body, user.as_bytes());
        if let Some(p) = pass {
            push_str(&mut body, p);
        }
    }
    frame(0x10, &body)
}

fn pkt_publish(
    topic: &str,
    payload: &[u8],
    qos: u8,
    retain: bool,
    dup: bool,
    pid: Option<u16>,
) -> Vec<u8> {
    let flags = (u8::from(dup) << 3) | ((qos & 3) << 1) | u8::from(retain);
    let mut body = Vec::new();
    push_str(&mut body, topic.as_bytes());
    if let Some(id) = pid {
        body.extend(id.to_be_bytes());
    }
    body.extend_from_slice(payload);
    frame(0x30 | flags, &body)
}

fn pkt_puback(pid: u16) -> Vec<u8> {
    let [hi, lo] = pid.to_be_bytes();
    vec![0x40, 0x02, hi, lo]
}

fn pkt_subscribe(pid: u16, filters: &[(&str, u8)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(pid.to_be_bytes());
    for &(filter, qos) in filters {
        push_str(&mut body, filter.as_bytes());
        body.push(qos);
    }
    frame(0x82, &body)
}

fn pkt_unsubscribe(pid: u16, filters: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(pid.to_be_bytes());
    for &filter in filters {
        push_str(&mut body, filter.as_bytes());
    }
    frame(0xa2, &body)
}

fn pkt_pingreq() -> Vec<u8> {
    vec![0xc0, 0x00]
}

fn pkt_disconnect() -> Vec<u8> {
    vec![0xe0, 0x00]
}

#[derive(Debug, PartialEq, Eq)]
struct DecodedPublish {
    topic: String,
    payload: Vec<u8>,
    qos: u8,
    retain: bool,
    dup: bool,
    pid: Option<u16>,
}

fn decode_server_publishes(mut bytes: &[u8]) -> Vec<DecodedPublish> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let b0 = bytes[0];
        assert_eq!(b0 >> 4, 3, "expected PUBLISH packet, got {b0:#x}");
        let dup = (b0 & 0x08) != 0;
        let qos = (b0 >> 1) & 0x03;
        let retain = (b0 & 0x01) != 0;
        let mut idx = 1;
        let mut rem = 0usize;
        let mut shift = 0u32;
        loop {
            let b = bytes[idx];
            idx += 1;
            rem += usize::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        let body = &bytes[idx..idx + rem];
        bytes = &bytes[idx + rem..];
        let tlen = usize::from(u16::from_be_bytes([body[0], body[1]]));
        let topic = String::from_utf8(body[2..2 + tlen].to_vec()).unwrap();
        let mut pos = 2 + tlen;
        let pid = if qos > 0 {
            let id = u16::from_be_bytes([body[pos], body[pos + 1]]);
            pos += 2;
            Some(id)
        } else {
            None
        };
        out.push(DecodedPublish {
            topic,
            payload: body[pos..].to_vec(),
            qos,
            retain,
            dup,
            pid,
        });
    }
    out
}

fn rows(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .filter_map(|s| match s {
            Seen::Row(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn connect_connack_return_codes_client_ids_and_takeover() {
    let mut net = mqtt_net(MqttConfig::new().with_host("mqtt.orbe.test"));
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    // 1. Valid CONNECT with username/password (accepted, auth not enforced).
    let mut c1 = MqttClient::open(&mut net, &mut air, ms(30.0), 40001, 100);
    c1.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect(
            "sensor-1",
            true,
            15,
            Some(("status/sensor-1", b"gone", 0, true)),
            Some(("alice", Some(b"secret"))),
        ),
    );
    assert_eq!(c1.drain(&mut net, &mut air, ms(50.0)), [0x20, 0x02, 0, 0]);
    assert!(!c1.got_fin);
    assert_eq!(net.mqtt_clients().len(), 1);
    assert_eq!(net.mqtt_clients()[0].client_id, "sensor-1");

    // 2. Empty ClientId with CleanSession = 1 -> accepted with deterministic assigned id.
    let mut c2 = MqttClient::open(&mut net, &mut air, ms(60.0), 40002, 200);
    c2.send(
        &mut net,
        &mut air,
        ms(70.0),
        &pkt_connect("", true, 0, None, None),
    );
    assert_eq!(c2.drain(&mut net, &mut air, ms(80.0)), [0x20, 0x02, 0, 0]);
    assert_eq!(net.mqtt_clients()[1].client_id, "orbe-client-1");

    // 3. Empty ClientId with CleanSession = 0 -> CONNACK 0x02 + TCP close (`[MQTT-3.1.3-8]`).
    let mut c3 = MqttClient::open(&mut net, &mut air, ms(90.0), 40003, 300);
    c3.send(
        &mut net,
        &mut air,
        ms(100.0),
        &pkt_connect("", false, 0, None, None),
    );
    assert_eq!(c3.drain(&mut net, &mut air, ms(110.0)), [0x20, 0x02, 0, 2]);
    assert!(c3.got_fin, "broker must close TCP after CONNACK 0x02");

    // 4. Unacceptable protocol level (3 and 5) -> CONNACK 0x01 + TCP close (`[MQTT-3.1.2-2]`).
    for (idx, level) in [3u8, 5u8].into_iter().enumerate() {
        let base = 130.0 + idx as f64 * 40.0;
        let mut c = MqttClient::open(&mut net, &mut air, ms(base), 40010 + idx as u16, 400);
        let mut body = Vec::new();
        push_str(&mut body, b"MQTT");
        body.push(level);
        body.push(0x02);
        body.extend(15u16.to_be_bytes());
        if level == 5 {
            body.push(0x00); // MQTT 5 properties length
        }
        push_str(&mut body, b"badver");
        c.send(&mut net, &mut air, ms(base + 10.0), &frame(0x10, &body));
        assert_eq!(
            c.drain(&mut net, &mut air, ms(base + 20.0)),
            [0x20, 0x02, 0, 1]
        );
        assert!(c.got_fin, "broker must close TCP after CONNACK 0x01");
    }

    // 5. Wrong protocol name -> closed without CONNACK.
    let mut c_proto = MqttClient::open(&mut net, &mut air, ms(220.0), 40020, 500);
    let mut body = Vec::new();
    push_str(&mut body, b"MQIsdp");
    body.extend([3, 2, 0, 10, 0, 1, b'x']);
    c_proto.send(&mut net, &mut air, ms(230.0), &frame(0x10, &body));
    assert!(c_proto.drain(&mut net, &mut air, ms(240.0)).is_empty());
    assert!(c_proto.got_fin);

    // 6. Non-CONNECT as first packet -> closed without CONNACK (`[MQTT-3.1.0-1]`).
    let mut c_first = MqttClient::open(&mut net, &mut air, ms(260.0), 40021, 600);
    c_first.send(&mut net, &mut air, ms(270.0), &pkt_pingreq());
    assert!(c_first.drain(&mut net, &mut air, ms(280.0)).is_empty());
    assert!(c_first.got_fin);

    // 7. Duplicate ClientId takeover (`[MQTT-3.1.4-2]`): disconnects c1 and triggers c1's Will.
    let mut c1_dup = MqttClient::open(&mut net, &mut air, ms(300.0), 40022, 700);
    c1_dup.send(
        &mut net,
        &mut air,
        ms(310.0),
        &pkt_connect("sensor-1", true, 0, None, None),
    );
    assert_eq!(
        c1_dup.drain(&mut net, &mut air, ms(320.0)),
        [0x20, 0x02, 0, 0]
    );
    let _ = c1.drain(&mut net, &mut air, ms(325.0));
    assert!(c1.got_fin, "old duplicate client must be disconnected");
    assert_eq!(net.mqtt_retained("status/sensor-1"), Some(&b"gone"[..]));

    // 8. Second CONNECT on an established connection is a protocol violation (`[MQTT-3.1.0-2]`).
    c2.send(
        &mut net,
        &mut air,
        ms(340.0),
        &pkt_connect("again", true, 0, None, None),
    );
    assert!(c2.drain(&mut net, &mut air, ms(350.0)).is_empty());
    assert!(c2.got_fin);
    // 9. A ClientId with CleanSession = 0 asks for a kept session, which the broker does not
    // keep: closed without CONNACK, with its own reason. It was once answered as clean.
    let prev = disconn_reasons(&air.seen).len();
    let mut c_kept = MqttClient::open(&mut net, &mut air, ms(360.0), 40023, 800);
    c_kept.send(
        &mut net,
        &mut air,
        ms(370.0),
        &pkt_connect("kept", false, 0, None, None),
    );
    assert!(c_kept.drain(&mut net, &mut air, ms(380.0)).is_empty());
    assert!(c_kept.got_fin);
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["persistent_session"]);
}

#[test]
fn publish_qos0_qos1_puback_packet_ids_and_broker_injection() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    let mut a = MqttClient::open(&mut net, &mut air, ms(30.0), 41001, 100);
    let mut b = MqttClient::open(&mut net, &mut air, ms(40.0), 41002, 200);
    a.send(
        &mut net,
        &mut air,
        ms(50.0),
        &pkt_connect("client-a", true, 0, None, None),
    );
    b.send(
        &mut net,
        &mut air,
        ms(55.0),
        &pkt_connect("client-b", true, 0, None, None),
    );
    assert_eq!(a.drain(&mut net, &mut air, ms(65.0)), [0x20, 0x02, 0, 0]);
    assert_eq!(b.drain(&mut net, &mut air, ms(70.0)), [0x20, 0x02, 0, 0]);

    // A subscribes at QoS 2 (downgraded to 1) and QoS 0 overlapping; B subscribes at QoS 0.
    a.send(
        &mut net,
        &mut air,
        ms(80.0),
        &pkt_subscribe(7, &[("sensors/+", 2), ("sensors/#", 0)]),
    );
    assert_eq!(
        a.drain(&mut net, &mut air, ms(90.0)),
        [0x90, 0x04, 0, 7, 1, 0]
    );
    b.send(
        &mut net,
        &mut air,
        ms(95.0),
        &pkt_subscribe(9, &[("sensors/#", 0)]),
    );
    assert_eq!(
        b.drain(&mut net, &mut air, ms(105.0)),
        [0x90, 0x03, 0, 9, 0]
    );

    // QoS 0 publish from A -> delivered to A (once, QoS 0) and B (QoS 0), no PUBACK.
    a.send(
        &mut net,
        &mut air,
        ms(110.0),
        &pkt_publish("sensors/temp", b"22.5", 0, false, false, None),
    );
    let a_rx = decode_server_publishes(&a.drain(&mut net, &mut air, ms(120.0)));
    let b_rx = decode_server_publishes(&b.drain(&mut net, &mut air, ms(125.0)));
    assert_eq!(a_rx.len(), 1);
    assert_eq!(a_rx[0].topic, "sensors/temp");
    assert_eq!(a_rx[0].payload, b"22.5");
    assert_eq!((a_rx[0].qos, a_rx[0].retain, a_rx[0].pid), (0, false, None));
    assert_eq!(b_rx, a_rx);
    assert_eq!(net.mqtt_topic("sensors/temp"), Some(&b"22.5"[..]));

    // QoS 1 publish from B -> PUBACK(42) to B, QoS 1 (pid=1) to A (overlapping subs -> delivered
    // once at max QoS 1), QoS 0 to B.
    b.send(
        &mut net,
        &mut air,
        ms(130.0),
        &pkt_publish("sensors/hum", b"55", 1, false, false, Some(42)),
    );
    let b_raw = b.drain(&mut net, &mut air, ms(140.0));
    assert_eq!(&b_raw[..4], &[0x40, 0x02, 0, 42]);
    let b_pubs = decode_server_publishes(&b_raw[4..]);
    assert_eq!(b_pubs.len(), 1);
    assert_eq!(
        (b_pubs[0].qos, b_pubs[0].pid, b_pubs[0].payload.as_slice()),
        (0, None, &b"55"[..])
    );

    let a_pubs = decode_server_publishes(&a.drain(&mut net, &mut air, ms(145.0)));
    assert_eq!(a_pubs.len(), 1);
    assert_eq!(a_pubs[0].qos, 1);
    let pid1 = a_pubs[0].pid.expect("non-zero packet id");
    assert_eq!(pid1, 1);

    // Second QoS 1 publish before A sends PUBACK -> distinct packet id (2).
    b.send(
        &mut net,
        &mut air,
        ms(150.0),
        &pkt_publish("sensors/hum", b"56", 1, false, false, Some(43)),
    );
    let _ = b.drain(&mut net, &mut air, ms(160.0));
    let a_pubs2 = decode_server_publishes(&a.drain(&mut net, &mut air, ms(165.0)));
    assert_eq!(a_pubs2.len(), 1);
    let pid2 = a_pubs2[0].pid.expect("second non-zero packet id");
    assert_eq!(pid2, 2);

    // A acknowledges both QoS 1 publishes with PUBACK.
    a.send(&mut net, &mut air, ms(170.0), &pkt_puback(pid1));
    a.send(&mut net, &mut air, ms(175.0), &pkt_puback(pid2));
    assert!(a.drain(&mut net, &mut air, ms(185.0)).is_empty());
    assert!(!a.got_fin);

    // Broker-originated live publish via Network::mqtt_publish -> QoS 0 to both subscribers.
    net.mqtt_publish(ms(190.0), "sensors/cmd", b"cal", false)
        .unwrap();
    let a_live = decode_server_publishes(&a.drain(&mut net, &mut air, ms(200.0)));
    let b_live = decode_server_publishes(&b.drain(&mut net, &mut air, ms(205.0)));
    assert_eq!(a_live.len(), 1);
    assert_eq!(
        (
            a_live[0].topic.as_str(),
            a_live[0].payload.as_slice(),
            a_live[0].qos,
            a_live[0].retain
        ),
        ("sensors/cmd", &b"cal"[..], 0, false)
    );
    assert_eq!(b_live, a_live);
    assert_eq!(net.mqtt_topic("sensors/cmd"), Some(&b"cal"[..]));

    // Error paths on Network::mqtt_publish.
    assert!(matches!(
        net.mqtt_publish(ms(1.0), "sensors/cmd", b"late", false),
        Err(MqttPublishError::PastEvent(_))
    ));
    for bad in ["", "a/+", "a/#", "a\0b"] {
        assert_eq!(
            net.mqtt_publish(ms(210.0), bad, b"x", false),
            Err(MqttPublishError::InvalidTopic)
        );
    }
    let mut no_mqtt =
        Network::new(Config::new(common::SSID, BSSID, common::channel(), Security::Open).unwrap());
    assert_eq!(
        no_mqtt.mqtt_publish(ms(1.0), "a", b"b", false),
        Err(MqttPublishError::NotEnabled)
    );
}

#[test]
fn retained_delivery_clearing_dollar_topics_and_unsubscribe() {
    let cfg = MqttConfig::new()
        .with_retained("cmd/relay", b"off")
        .with_retained("$SYS/version", b"1");
    let mut net = mqtt_net(cfg);
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    assert_eq!(net.mqtt_retained("cmd/relay"), Some(&b"off"[..]));
    assert_eq!(net.mqtt_retained("$SYS/version"), Some(&b"1"[..]));

    // Client 1 subscribes to "#" -> gets "cmd/relay" with retain=true, MUST NOT get "$SYS/version".
    let mut c1 = MqttClient::open(&mut net, &mut air, ms(30.0), 42001, 100);
    c1.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect("c1", true, 0, None, None),
    );
    assert_eq!(c1.drain(&mut net, &mut air, ms(50.0)), [0x20, 0x02, 0, 0]);
    c1.send(&mut net, &mut air, ms(55.0), &pkt_subscribe(1, &[("#", 1)]));
    let raw = c1.drain(&mut net, &mut air, ms(65.0));
    assert_eq!(&raw[..5], &[0x90, 0x03, 0, 1, 1]);
    let retained = decode_server_publishes(&raw[5..]);
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].topic, "cmd/relay");
    assert_eq!(retained[0].payload, b"off");
    assert!(retained[0].retain);
    assert_eq!(retained[0].qos, 0);

    // Explicitly subscribing to "$SYS/#" DOES deliver "$SYS/version".
    c1.send(
        &mut net,
        &mut air,
        ms(70.0),
        &pkt_subscribe(2, &[("$SYS/#", 0)]),
    );
    let raw = c1.drain(&mut net, &mut air, ms(80.0));
    assert_eq!(&raw[..5], &[0x90, 0x03, 0, 2, 0]);
    let sys = decode_server_publishes(&raw[5..]);
    assert_eq!(sys.len(), 1);
    assert_eq!(
        (sys[0].topic.as_str(), sys[0].retain),
        ("$SYS/version", true)
    );

    // Publishing retained QoS 1 replaces stored value; existing subscriber gets retain=false.
    c1.send(
        &mut net,
        &mut air,
        ms(85.0),
        &pkt_publish("cmd/relay", b"on", 1, true, false, Some(10)),
    );
    let raw = c1.drain(&mut net, &mut air, ms(95.0));
    assert_eq!(&raw[..4], &[0x40, 0x02, 0, 10]);
    let live = decode_server_publishes(&raw[4..]);
    assert_eq!(live.len(), 1);
    assert_eq!(
        (live[0].payload.as_slice(), live[0].retain, live[0].qos),
        (&b"on"[..], false, 1)
    );
    assert_eq!(net.mqtt_retained("cmd/relay"), Some(&b"on"[..]));
    c1.send(
        &mut net,
        &mut air,
        ms(100.0),
        &pkt_puback(live[0].pid.unwrap()),
    );

    // New subscriber c2 receives retained QoS 1 message with retain=true and qos=1.
    let mut c2 = MqttClient::open(&mut net, &mut air, ms(110.0), 42002, 200);
    c2.send(
        &mut net,
        &mut air,
        ms(120.0),
        &pkt_connect("c2", true, 0, None, None),
    );
    assert_eq!(c2.drain(&mut net, &mut air, ms(130.0)), [0x20, 0x02, 0, 0]);
    c2.send(
        &mut net,
        &mut air,
        ms(135.0),
        &pkt_subscribe(3, &[("cmd/+", 1)]),
    );
    let raw = c2.drain(&mut net, &mut air, ms(145.0));
    assert_eq!(&raw[..5], &[0x90, 0x03, 0, 3, 1]);
    let c2_ret = decode_server_publishes(&raw[5..]);
    assert_eq!(c2_ret.len(), 1);
    assert_eq!(
        (
            c2_ret[0].payload.as_slice(),
            c2_ret[0].retain,
            c2_ret[0].qos
        ),
        (&b"on"[..], true, 1)
    );
    c2.send(
        &mut net,
        &mut air,
        ms(150.0),
        &pkt_puback(c2_ret[0].pid.unwrap()),
    );

    // Empty payload with retain=true clears retained message (`[MQTT-3.3.1-10]`, `[MQTT-3.3.1-11]`)
    // while still forwarding live empty payload to existing subscribers.
    c1.send(
        &mut net,
        &mut air,
        ms(160.0),
        &pkt_publish("cmd/relay", b"", 0, true, false, None),
    );
    let c2_clr = decode_server_publishes(&c2.drain(&mut net, &mut air, ms(170.0)));
    assert_eq!(c2_clr.len(), 1);
    assert!(c2_clr[0].payload.is_empty());
    assert!(!c2_clr[0].retain);
    assert_eq!(net.mqtt_retained("cmd/relay"), None);

    // Re-subscribing after clear receives NO retained message.
    c2.send(
        &mut net,
        &mut air,
        ms(180.0),
        &pkt_subscribe(4, &[("cmd/+", 1)]),
    );
    assert_eq!(
        c2.drain(&mut net, &mut air, ms(190.0)),
        [0x90, 0x03, 0, 4, 1]
    );

    // UNSUBSCRIBE stops future deliveries and returns UNSUBACK.
    c2.send(
        &mut net,
        &mut air,
        ms(200.0),
        &pkt_unsubscribe(5, &["cmd/+", "never/subscribed"]),
    );
    assert_eq!(c2.drain(&mut net, &mut air, ms(210.0)), [0xb0, 0x02, 0, 5]);
    net.mqtt_publish(ms(215.0), "cmd/relay", b"after-unsub", false)
        .unwrap();
    assert!(c2.drain(&mut net, &mut air, ms(225.0)).is_empty());
}

#[test]
fn ping_keepalive_expiry_at_1_5x_and_last_will_vs_clean_disconnect() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    // Watcher subscribes to "will/#" with keepalive = 0 (never times out).
    let mut watch = MqttClient::open(&mut net, &mut air, ms(30.0), 43001, 100);
    watch.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect("watcher", true, 0, None, None),
    );
    assert_eq!(
        watch.drain(&mut net, &mut air, ms(50.0)),
        [0x20, 0x02, 0, 0]
    );
    watch.send(
        &mut net,
        &mut air,
        ms(55.0),
        &pkt_subscribe(1, &[("will/#", 1)]),
    );
    assert_eq!(
        watch.drain(&mut net, &mut air, ms(65.0)),
        [0x90, 0x03, 0, 1, 1]
    );

    // 1. Keepalive client: keep_alive = 2s -> expires at 3.0s of silence.
    let mut ka = MqttClient::open(&mut net, &mut air, ms(100.0), 43002, 200);
    ka.send(
        &mut net,
        &mut air,
        ms(110.0),
        &pkt_connect(
            "ka-client",
            true,
            2,
            Some(("will/ka", b"timed-out", 1, true)),
            None,
        ),
    );
    assert_eq!(ka.drain(&mut net, &mut air, ms(120.0)), [0x20, 0x02, 0, 0]);

    // PINGREQ at 2.6s (2.49s after CONNECT, before 3.0s) resets the 3.0s deadline.
    ka.send(&mut net, &mut air, ms(2600.0), &pkt_pingreq());
    assert_eq!(ka.drain(&mut net, &mut air, ms(2610.0)), [0xd0, 0x00]);
    assert!(!ka.got_fin);

    // Still alive at 5590 ms (2.99s after PINGREQ).
    assert!(ka.drain(&mut net, &mut air, ms(5590.0)).is_empty());
    assert!(!ka.got_fin);
    assert!(watch.drain(&mut net, &mut air, ms(5595.0)).is_empty());

    // Expires at 5600 ms (exactly 3.0s = 1.5 * 2s after PINGREQ): FIN + Will published!
    let _ = ka.drain(&mut net, &mut air, ms(5610.0));
    assert!(ka.got_fin, "keepalive must expire at 1.5x interval");
    let will_rx = decode_server_publishes(&watch.drain(&mut net, &mut air, ms(5620.0)));
    assert_eq!(will_rx.len(), 1);
    assert_eq!(
        (
            will_rx[0].topic.as_str(),
            will_rx[0].payload.as_slice(),
            will_rx[0].qos,
            will_rx[0].retain
        ),
        ("will/ka", &b"timed-out"[..], 1, false)
    );
    assert_eq!(net.mqtt_retained("will/ka"), Some(&b"timed-out"[..]));
    watch.send(
        &mut net,
        &mut air,
        ms(5625.0),
        &pkt_puback(will_rx[0].pid.unwrap()),
    );

    // 2. Unclean TCP FIN without MQTT DISCONNECT publishes Will.
    let mut fin_cli = MqttClient::open(&mut net, &mut air, ms(5700.0), 43003, 300);
    fin_cli.send(
        &mut net,
        &mut air,
        ms(5710.0),
        &pkt_connect(
            "fin-cli",
            true,
            0,
            Some(("will/fin", b"eof", 0, false)),
            None,
        ),
    );
    assert_eq!(
        fin_cli.drain(&mut net, &mut air, ms(5720.0)),
        [0x20, 0x02, 0, 0]
    );
    fin_cli.send_fin(&mut net, &mut air, ms(5730.0));
    let w_fin = decode_server_publishes(&watch.drain(&mut net, &mut air, ms(5745.0)));
    assert_eq!(w_fin.len(), 1);
    assert_eq!(
        (w_fin[0].topic.as_str(), w_fin[0].payload.as_slice()),
        ("will/fin", &b"eof"[..])
    );

    // 3. Unclean TCP RST publishes Will.
    let mut rst_cli = MqttClient::open(&mut net, &mut air, ms(5800.0), 43004, 400);
    rst_cli.send(
        &mut net,
        &mut air,
        ms(5810.0),
        &pkt_connect(
            "rst-cli",
            true,
            0,
            Some(("will/rst", b"reset", 0, false)),
            None,
        ),
    );
    assert_eq!(
        rst_cli.drain(&mut net, &mut air, ms(5820.0)),
        [0x20, 0x02, 0, 0]
    );
    rst_cli.send_rst(&mut net, &mut air, ms(5830.0));
    let w_rst = decode_server_publishes(&watch.drain(&mut net, &mut air, ms(5845.0)));
    assert_eq!(w_rst.len(), 1);
    assert_eq!(
        (w_rst[0].topic.as_str(), w_rst[0].payload.as_slice()),
        ("will/rst", &b"reset"[..])
    );

    // 4. Clean MQTT DISCONNECT discards Will (`[MQTT-3.14.4-3]`).
    let mut clean_cli = MqttClient::open(&mut net, &mut air, ms(5900.0), 43005, 500);
    clean_cli.send(
        &mut net,
        &mut air,
        ms(5910.0),
        &pkt_connect(
            "clean-cli",
            true,
            0,
            Some(("will/clean", b"should-not-fire", 1, true)),
            None,
        ),
    );
    assert_eq!(
        clean_cli.drain(&mut net, &mut air, ms(5920.0)),
        [0x20, 0x02, 0, 0]
    );
    clean_cli.send(&mut net, &mut air, ms(5930.0), &pkt_disconnect());
    let _ = clean_cli.drain(&mut net, &mut air, ms(5940.0));
    assert!(clean_cli.got_fin);
    assert!(watch.drain(&mut net, &mut air, ms(5950.0)).is_empty());
    assert_eq!(net.mqtt_retained("will/clean"), None);

    // Watcher (keep_alive = 0) stays connected even after 30 s of silence.
    run_step(&mut net, &mut air, ms(36_000.0));
    assert!(watch.drain(&mut net, &mut air, ms(36_010.0)).is_empty());
    assert!(!watch.got_fin);
    assert_eq!(net.mqtt_clients().len(), 1);
    assert_eq!(net.mqtt_clients()[0].client_id, "watcher");
}

#[test]
fn malformed_protocol_violations_fragmented_bytes_and_fuzz_never_panic() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    // 1. Byte-by-byte fragmented delivery of CONNECT, SUBSCRIBE, PUBLISH, PINGREQ, DISCONNECT.
    let mut frag = MqttClient::open(&mut net, &mut air, ms(30.0), 44000, 100);
    let mut stream = Vec::new();
    stream.extend(pkt_connect("frag-cli", true, 10, None, None));
    stream.extend(pkt_subscribe(1, &[("frag/+", 1)]));
    stream.extend(pkt_publish("frag/a", b"ok", 1, false, false, Some(2)));
    stream.extend(pkt_pingreq());
    stream.extend(pkt_disconnect());

    let mut t = 40.0;
    let mut rx = Vec::new();
    for &byte in &stream {
        frag.send(&mut net, &mut air, ms(t), &[byte]);
        t += 2.0;
        rx.extend(frag.drain(&mut net, &mut air, ms(t)));
        t += 1.0;
    }
    assert!(frag.got_fin);
    // CONNACK (4) + SUBACK (5) + PUBACK (4) + echoed PUBLISH (2+2+6+2+2 = 14) + PINGRESP (2).
    assert_eq!(&rx[..4], &[0x20, 0x02, 0, 0]);
    assert_eq!(&rx[4..9], &[0x90, 0x03, 0, 1, 1]);
    assert_eq!(&rx[9..13], &[0x40, 0x02, 0, 2]);
    assert_eq!(&rx[rx.len() - 2..], &[0xd0, 0x00]);
    assert_eq!(net.mqtt_topic("frag/a"), Some(&b"ok"[..]));

    // 2. Protocol violations after CONNECT must each close the connection cleanly.
    let bad_after_connect: Vec<Vec<u8>> = vec![
        vec![0x00, 0x00],                                  // reserved type 0
        vec![0xf0, 0x00],                                  // reserved type 15
        vec![0x20, 0x02, 0, 0],                            // CONNACK from client
        vec![0x90, 0x03, 0, 1, 0],                         // SUBACK from client
        vec![0xb0, 0x02, 0, 1],                            // UNSUBACK from client
        vec![0xd0, 0x00],                                  // PINGRESP from client
        vec![0x50, 0x02, 0, 1],                            // PUBREC (QoS 2 excluded)
        vec![0x62, 0x02, 0, 1],                            // PUBREL (QoS 2 excluded)
        vec![0x70, 0x02, 0, 1],                            // PUBCOMP (QoS 2 excluded)
        vec![0xc1, 0x00],                                  // PINGREQ bad flags
        vec![0xc0, 0x01, 0x00],                            // PINGREQ non-zero rem_len
        vec![0xe1, 0x00],                                  // DISCONNECT bad flags
        vec![0xe0, 0x01, 0x00],                            // DISCONNECT non-zero rem_len
        vec![0x41, 0x02, 0, 1],                            // PUBACK bad flags
        vec![0x40, 0x02, 0, 0],                            // PUBACK packet_id 0
        vec![0x40, 0x03, 0, 1, 0],                         // PUBACK bad rem_len
        pkt_publish("a/+/b", b"x", 0, false, false, None), // wildcard '+' in PUBLISH
        pkt_publish("a/#", b"x", 0, false, false, None),   // wildcard '#' in PUBLISH
        pkt_publish("", b"x", 0, false, false, None),      // empty PUBLISH topic
        pkt_publish("a\0b", b"x", 0, false, false, None),  // NUL in PUBLISH topic
        pkt_publish("a", b"x", 0, false, true, None),      // QoS 0 with DUP=1
        pkt_publish("a", b"x", 1, false, false, Some(0)),  // QoS 1 with packet_id 0
        pkt_publish("a", b"x", 2, false, false, Some(1)),  // QoS 2 excluded
        pkt_publish("a", b"x", 3, false, false, Some(1)),  // QoS 3 malformed
        frame(0x30, &[0, 2, 0xff, 0xfe]),                  // invalid UTF-8 topic
        frame(0x80, &[0, 1, 0, 1, b'a', 0]),               // SUBSCRIBE bad flags (0x80)
        pkt_subscribe(0, &[("a", 0)]),                     // SUBSCRIBE packet_id 0
        frame(0x82, &[0, 1]),                              // SUBSCRIBE empty filter list
        pkt_subscribe(1, &[("a/#/b", 0)]),                 // invalid '#' filter
        pkt_subscribe(1, &[("a+b", 0)]),                   // invalid '+' filter
        pkt_subscribe(1, &[("", 0)]),                      // empty filter
        pkt_subscribe(1, &[("a", 3)]),                     // QoS 3 in SUBSCRIBE
        pkt_subscribe(1, &[("a", 4)]),                     // reserved bits in SUBSCRIBE QoS
        frame(0xa0, &[0, 1, 0, 1, b'a']),                  // UNSUBSCRIBE bad flags
        pkt_unsubscribe(0, &["a"]),                        // UNSUBSCRIBE packet_id 0
        frame(0xa2, &[0, 1]),                              // UNSUBSCRIBE empty filter list
        vec![0x30, 0x80, 0x80, 0x80, 0x80, 0x01],          // 5-byte remaining length
    ];

    for (i, bad) in bad_after_connect.iter().enumerate() {
        let base = 500.0 + i as f64 * 40.0;
        let sport = 45000 + i as u16;
        let mut c = MqttClient::open(&mut net, &mut air, ms(base), sport, 1000 + i as u32 * 100);
        c.send(
            &mut net,
            &mut air,
            ms(base + 10.0),
            &pkt_connect(&format!("bad-{i}"), true, 0, None, None),
        );
        assert_eq!(
            c.drain(&mut net, &mut air, ms(base + 18.0)),
            [0x20, 0x02, 0, 0]
        );
        c.send(&mut net, &mut air, ms(base + 20.0), bad);
        let _ = c.drain(&mut net, &mut air, ms(base + 30.0));
        assert!(
            c.got_fin,
            "case {i} ({bad:02x?}) must close TCP as a protocol violation"
        );
        // Cleanly acknowledge our own FIN so TIME-WAIT slots stay well under MAX_CONNECTIONS.
        c.send_rst(&mut net, &mut air, ms(base + 32.0));
    }

    // 3. Malformed CONNECT flag combinations.
    let bad_connects: Vec<Vec<u8>> = vec![
        // Reserved flag bit 0 = 1 (`[MQTT-3.1.2-3]`).
        frame(
            0x10,
            &[0, 4, b'M', b'Q', b'T', b'T', 4, 0x03, 0, 10, 0, 1, b'a'],
        ),
        // Will flag 0 with will_qos = 1 (`[MQTT-3.1.2-11]`).
        frame(
            0x10,
            &[0, 4, b'M', b'Q', b'T', b'T', 4, 0x0a, 0, 10, 0, 1, b'a'],
        ),
        // Will flag 0 with will_retain = 1 (`[MQTT-3.1.2-13]`).
        frame(
            0x10,
            &[0, 4, b'M', b'Q', b'T', b'T', 4, 0x22, 0, 10, 0, 1, b'a'],
        ),
        // Password flag 1 with username flag 0 (`[MQTT-3.1.2-22]`).
        frame(
            0x10,
            &[
                0, 4, b'M', b'Q', b'T', b'T', 4, 0x42, 0, 10, 0, 1, b'a', 0, 1, b'p',
            ],
        ),
        // Will flag 1 with wildcard in will topic.
        pkt_connect("w", true, 0, Some(("bad/#", b"m", 0, false)), None),
        // Will flag 1 with will_qos = 3.
        pkt_connect("w", true, 0, Some(("ok", b"m", 3, false)), None),
        // Trailing bytes after CONNECT payload.
        frame(
            0x10,
            &[
                0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 10, 0, 1, b'a', 0x99,
            ],
        ),
    ];
    for (i, bad) in bad_connects.iter().enumerate() {
        let base = 2500.0 + i as f64 * 40.0;
        let sport = 46000 + i as u16;
        let mut c = MqttClient::open(&mut net, &mut air, ms(base), sport, 5000 + i as u32 * 100);
        c.send(&mut net, &mut air, ms(base + 10.0), bad);
        assert!(c.drain(&mut net, &mut air, ms(base + 20.0)).is_empty());
        assert!(c.got_fin, "bad CONNECT {i} must close without CONNACK");
        c.send_rst(&mut net, &mut air, ms(base + 22.0));
    }

    // 4. Truncated prefixes and random mutations over TCP never panic.
    let mut rng = Rng(0x51a7_cafe_d00d_beef);
    let corpus = [
        pkt_connect(
            "fuzz",
            true,
            10,
            Some(("w/t", b"msg", 1, true)),
            Some(("u", Some(b"p"))),
        ),
        pkt_subscribe(1, &[("a/+/b/#", 2)]),
        pkt_publish("a/x/b/c", b"payload", 1, true, false, Some(2)),
        pkt_unsubscribe(3, &["a/+/b/#"]),
    ];
    let mut t = 3000.0;
    for (idx, sample) in corpus.iter().enumerate() {
        for cut in 1..sample.len() {
            let sport = 47000 + ((idx * 64 + cut) % 1000) as u16;
            let mut c = MqttClient::open(&mut net, &mut air, ms(t), sport, 9000);
            c.send(&mut net, &mut air, ms(t + 6.0), &sample[..cut]);
            c.send_fin(&mut net, &mut air, ms(t + 8.0));
            let _ = c.drain(&mut net, &mut air, ms(t + 12.0));
            c.send_rst(&mut net, &mut air, ms(t + 14.0));
            t += 20.0;
        }
        for _ in 0..16 {
            let mut mutated = sample.clone();
            let pos = (rng.next() as usize) % mutated.len();
            mutated[pos] ^= ((rng.next() & 0xff) as u8).max(1);
            let sport = 48000 + (rng.next() % 1000) as u16;
            let mut c = MqttClient::open(&mut net, &mut air, ms(t), sport, 12000);
            c.send(&mut net, &mut air, ms(t + 6.0), &mutated);
            c.send_rst(&mut net, &mut air, ms(t + 10.0));
            run_step(&mut net, &mut air, ms(t + 12.0));
            t += 15.0;
        }
    }
}

#[test]
fn split_and_clone_rewind_determinism_byte_for_byte() {
    let run_scenario = |split_seed: Option<u64>, clone_at: Option<Time>| -> (Vec<Seen>, Network) {
        let cfg = Config::new(
            common::SSID,
            BSSID,
            common::channel(),
            Security::Wpa2Psk {
                passphrase: PASSPHRASE,
            },
        )
        .unwrap()
        .with_counter(ANONCE)
        .with_mqtt(
            MqttConfig::new()
                .with_host("mqtt.orbe.test")
                .with_retained("cmd/relay", b"off"),
        )
        .unwrap();
        let mut net = Network::new(cfg);
        let sta = Supplicant::new(PASSPHRASE);
        let mut pn = 1u64;
        let mut seal = |msdu: &[u8]| {
            let mpdu = sta.sealed(&ANONCE, pn, BSSID, msdu);
            pn += 1;
            mpdu
        };

        // Join WPA2-PSK via scripted 4-way handshake prefix.
        let (mut join_script, _) = common::subnet_session();
        join_script.steps.truncate(4);
        let mut air = Air::new(join_script);
        air.run_through(&mut net, ms(50.0));

        // Open TCP connection to port 1883 at 55 ms.
        let cli_isn = 0x0600_0000u32;
        deliver_at(
            &mut net,
            &mut air,
            ms(55.0),
            seal(&lan::tcp(
                LEASE,
                49000,
                ROUTER,
                MQTT_PORT,
                cli_isn,
                0,
                TCP_SYN,
                5760,
                Some(1436),
                &[],
            )),
        );
        run_step(&mut net, &mut air, ms(60.0));
        let sa_frame = data_sent(&air).into_iter().last().unwrap();
        let (_, sa_msdu) = sta.open(&ANONCE, &sa_frame.mpdu).unwrap();
        let srv_seq = lan::read_tcp(&sa_msdu).seq.wrapping_add(1);
        let mut cli_seq = cli_isn + 1;

        deliver_at(
            &mut net,
            &mut air,
            ms(60.0),
            seal(&lan::tcp(
                LEASE,
                49000,
                ROUTER,
                MQTT_PORT,
                cli_seq,
                srv_seq,
                TCP_ACK,
                5760,
                None,
                &[],
            )),
        );

        // Send CONNECT (keepalive=2s + Will) + SUBSCRIBE in one flight, split across two segments.
        let mut flight = pkt_connect(
            "det-cli",
            true,
            2,
            Some(("status/det", b"lost", 0, true)),
            None,
        );
        flight.extend(pkt_subscribe(1, &[("cmd/#", 1)]));
        let mid = flight.len() / 2;
        for (idx, chunk) in [&flight[..mid], &flight[mid..]].into_iter().enumerate() {
            deliver_at(
                &mut net,
                &mut air,
                ms(65.0 + idx as f64 * 5.0),
                seal(&lan::tcp(
                    LEASE,
                    49000,
                    ROUTER,
                    MQTT_PORT,
                    cli_seq,
                    srv_seq,
                    TCP_PSH | TCP_ACK,
                    5760,
                    None,
                    chunk,
                )),
            );
            cli_seq = cli_seq.wrapping_add(chunk.len() as u32);
        }

        // Advance with optional random splits and optional clone/rewind.
        let advance =
            |net: &mut Network, air: &mut Air, from: Time, to: Time, rng: &mut Option<Rng>| {
                let mut cur = from;
                while cur < to {
                    let next = match rng {
                        Some(r) => {
                            let span = to.as_ps() - cur.as_ps();
                            if span <= 1 {
                                to
                            } else {
                                let reach = 1u64 << r.below(38);
                                Time::from_ps(cur.as_ps() + 1 + r.below(reach.min(span)))
                            }
                        }
                        None => to,
                    };
                    run_step(net, air, next);
                    cur = next;
                }
            };

        let mut rng = split_seed.map(|s| Rng(s.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1));
        let finish_from = |mut n: Network, mut a: Air, from: Time, mut rng_local: Option<Rng>| {
            if from <= ms(100.0) {
                advance(&mut n, &mut a, from, ms(100.0), &mut rng_local);
                n.mqtt_publish(ms(100.0), "cmd/relay", b"on", true).unwrap();
                advance(&mut n, &mut a, ms(100.0), ms(3200.0), &mut rng_local);
            } else {
                advance(&mut n, &mut a, from, ms(3200.0), &mut rng_local);
            }
            (a.seen, n)
        };

        if let Some(cut) = clone_at {
            if cut <= ms(100.0) {
                advance(&mut net, &mut air, ms(70.0), cut, &mut rng);
            } else {
                advance(&mut net, &mut air, ms(70.0), ms(100.0), &mut rng);
                net.mqtt_publish(ms(100.0), "cmd/relay", b"on", true)
                    .unwrap();
                advance(&mut net, &mut air, ms(100.0), cut, &mut rng);
            }
            let copy_net = net.clone();
            let copy_air = air.clone();

            // Advance a twin past keepalive timeout (3070 ms), then rewind via `clone_from`.
            let mut rewound = net.clone();
            let mut scratch_air = air.clone();
            run_step(&mut rewound, &mut scratch_air, ms(3500.0));
            rewound.clone_from(&net);
            assert_eq!(rewound, copy_net);

            let (seen1, net1) = finish_from(copy_net, copy_air, cut, None);
            let (seen2, net2) = finish_from(rewound, air, cut, None);
            assert_eq!(seen1, seen2, "clone vs rewound at {cut:?}");
            assert_eq!(net1, net2, "clone vs rewound state at {cut:?}");
            return (seen1, net1);
        }

        finish_from(net, air, ms(70.0), rng)
    };

    let (want_seen, want_net) = run_scenario(None, None);
    // Sanity check: keepalive timeout fired and published Will ("status/det" = "lost").
    assert_eq!(want_net.mqtt_retained("status/det"), Some(&b"lost"[..]));
    assert!(
        rows(&want_seen)
            .iter()
            .any(|r| r.contains(r#""event":"mqtt_disconn""#)
                && r.contains(r#""reason":"keep_alive_timeout""#))
    );

    // Clone & rewind at key boundaries: mid-exchange, right before/at/after 1.5x keepalive (3070ms).
    for cut in [
        ms(75.0),
        ms(100.0),
        ms(500.0),
        ms(3069.999),
        ms(3070.0),
        ms(3070.001),
    ] {
        let (got_seen, got_net) = run_scenario(None, Some(cut));
        assert_eq!(got_seen, want_seen, "clone at {cut:?}");
        assert_eq!(got_net, want_net, "clone at {cut:?}");
    }

    // Random run_until splits across 16 seeds match byte for byte.
    for seed in 1..=16u64 {
        let (got_seen, got_net) = run_scenario(Some(seed), None);
        assert_eq!(got_seen, want_seen, "split seed {seed}");
        assert_eq!(got_net, want_net, "split seed {seed}");
    }
}

#[test]
fn multi_segment_large_publish_and_broker_hostname_dns() {
    // Verify with_mqtt before with_subnet still registers the broker hostname in DNS.
    let cfg = Config::new(common::SSID, BSSID, common::channel(), Security::Open)
        .unwrap()
        .with_mqtt(MqttConfig::new().with_host("mqtt.orbe.test"))
        .unwrap()
        .with_subnet(orbe_net::Subnet::default())
        .unwrap();
    let mut net = Network::new(cfg);
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    // DNS type A lookup for mqtt.orbe.test resolves to 192.168.1.1.
    let mut dns_query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in "mqtt.orbe.test".split('.') {
        dns_query.push(label.len() as u8);
        dns_query.extend(label.as_bytes());
    }
    dns_query.extend([0, 0, 1, 0, 1]);
    deliver_at(
        &mut net,
        &mut air,
        ms(22.0),
        clear(STA, BSSID, &lan::udp(LEASE, 53000, ROUTER, 53, &dns_query)),
    );
    run_step(&mut net, &mut air, ms(28.0));
    assert!(
        rows(&air.seen)
            .iter()
            .any(|r| r.contains(r#""event":"dns""#)
                && r.contains(r#""name":"mqtt.orbe.test""#)
                && r.contains(r#""answer":"192.168.1.1""#)),
        "expected DNS answer for mqtt.orbe.test: {:?}",
        rows(&air.seen)
    );

    // Multi-segment PUBLISH (> 1436 bytes, 2-byte Remaining Length) across 3 TCP segments.
    let mut c = MqttClient::open(&mut net, &mut air, ms(30.0), 49500, 100);
    c.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect("big-cli", true, 0, None, None),
    );
    assert_eq!(c.drain(&mut net, &mut air, ms(50.0)), [0x20, 0x02, 0, 0]);
    c.send(
        &mut net,
        &mut air,
        ms(55.0),
        &pkt_subscribe(1, &[("bulk/data", 1)]),
    );
    assert_eq!(c.drain(&mut net, &mut air, ms(65.0)), [0x90, 0x03, 0, 1, 1]);

    let big_payload: Vec<u8> = (0..3200u32).map(|i| ((i * 13 + 7) & 0xff) as u8).collect();
    let big_pkt = pkt_publish("bulk/data", &big_payload, 1, true, false, Some(77));
    let mut t = 70.0;
    for chunk in big_pkt.chunks(1400) {
        c.send(&mut net, &mut air, ms(t), chunk);
        t += 5.0;
    }
    let raw = c.drain(&mut net, &mut air, ms(t + 20.0));
    assert_eq!(&raw[..4], &[0x40, 0x02, 0, 77]);
    let echoed = decode_server_publishes(&raw[4..]);
    assert_eq!(echoed.len(), 1);
    assert_eq!(echoed[0].topic, "bulk/data");
    assert_eq!(echoed[0].payload, big_payload);
    assert_eq!(net.mqtt_retained("bulk/data"), Some(big_payload.as_slice()));
}

fn disconn_reasons(seen: &[Seen]) -> Vec<String> {
    rows(seen)
        .into_iter()
        .filter(|r| r.contains(r#""event":"mqtt_disconn""#))
        .map(|r| {
            let rest = r
                .split(r#""reason":""#)
                .nth(1)
                .unwrap_or_else(|| panic!("mqtt_disconn row missing reason: {r}"));
            rest.split('"').next().unwrap().to_string()
        })
        .collect()
}

#[test]
fn server_assigned_client_id_skips_connected_ids() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    let mut first = MqttClient::open(&mut net, &mut air, ms(30.0), 49601, 100);
    first.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect(
            "orbe-client-1",
            true,
            0,
            Some(("will/assigned-1", b"kicked", 0, true)),
            None,
        ),
    );
    assert_eq!(
        first.drain(&mut net, &mut air, ms(50.0)),
        [0x20, 0x02, 0, 0]
    );

    let mut second = MqttClient::open(&mut net, &mut air, ms(60.0), 49602, 200);
    second.send(
        &mut net,
        &mut air,
        ms(70.0),
        &pkt_connect(
            "orbe-client-2",
            true,
            0,
            Some(("will/assigned-2", b"kicked", 0, true)),
            None,
        ),
    );
    assert_eq!(
        second.drain(&mut net, &mut air, ms(80.0)),
        [0x20, 0x02, 0, 0]
    );

    let mut empty = MqttClient::open(&mut net, &mut air, ms(90.0), 49603, 300);
    empty.send(
        &mut net,
        &mut air,
        ms(100.0),
        &pkt_connect("", true, 0, None, None),
    );
    assert_eq!(
        empty.drain(&mut net, &mut air, ms(110.0)),
        [0x20, 0x02, 0, 0]
    );

    let _ = first.drain(&mut net, &mut air, ms(120.0));
    let _ = second.drain(&mut net, &mut air, ms(125.0));
    assert!(!first.got_fin, "orbe-client-1 must not be taken over");
    assert!(!second.got_fin, "orbe-client-2 must not be taken over");
    assert!(net.mqtt_retained("will/assigned-1").is_none());
    assert!(net.mqtt_retained("will/assigned-2").is_none());
    assert!(disconn_reasons(&air.seen).is_empty());

    let ids: Vec<String> = net
        .mqtt_clients()
        .into_iter()
        .map(|c| c.client_id)
        .collect();
    assert_eq!(ids, vec!["orbe-client-1", "orbe-client-2", "orbe-client-3"]);
}

#[test]
fn disconnect_rows_report_every_session_end_and_broker_close_reason() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    let mut t = 30.0;
    let mut sport = 49700u16;
    let mut next_port = || {
        let p = sport;
        sport += 1;
        p
    };

    let mut c = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 100);
    t += 10.0;
    c.send(
        &mut net,
        &mut air,
        ms(t),
        &pkt_connect("clean", true, 0, Some(("will/clean", b"x", 0, true)), None),
    );
    t += 10.0;
    assert_eq!(c.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
    let prev = disconn_reasons(&air.seen).len();
    t += 10.0;
    c.send(&mut net, &mut air, ms(t), &pkt_disconnect());
    t += 10.0;
    let _ = c.drain(&mut net, &mut air, ms(t));
    assert!(c.got_fin);
    assert!(net.mqtt_retained("will/clean").is_none());
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["disconnect"]);
    t += 5.0;
    c.send_rst(&mut net, &mut air, ms(t));

    for (idx, use_rst) in [false, true].into_iter().enumerate() {
        t += 15.0;
        let mut c = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 200 + idx as u32);
        t += 10.0;
        c.send(
            &mut net,
            &mut air,
            ms(t),
            &pkt_connect(&format!("tcp-{idx}"), true, 0, None, None),
        );
        t += 10.0;
        assert_eq!(c.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
        let prev = disconn_reasons(&air.seen).len();
        t += 10.0;
        if use_rst {
            c.send_rst(&mut net, &mut air, ms(t));
        } else {
            c.send_fin(&mut net, &mut air, ms(t));
        }
        t += 10.0;
        let _ = c.drain(&mut net, &mut air, ms(t));
        assert_eq!(&disconn_reasons(&air.seen)[prev..], ["tcp_close"]);
        if !use_rst {
            t += 5.0;
            c.send_rst(&mut net, &mut air, ms(t));
        }
    }

    t += 15.0;
    let mut ka = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 300);
    t += 10.0;
    ka.send(
        &mut net,
        &mut air,
        ms(t),
        &pkt_connect("ka-reason", true, 1, None, None),
    );
    t += 10.0;
    assert_eq!(ka.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
    let prev = disconn_reasons(&air.seen).len();
    t += 1600.0;
    let _ = ka.drain(&mut net, &mut air, ms(t));
    assert!(ka.got_fin);
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["keep_alive_timeout"]);
    t += 5.0;
    ka.send_rst(&mut net, &mut air, ms(t));

    t += 15.0;
    let mut old = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 400);
    t += 10.0;
    old.send(
        &mut net,
        &mut air,
        ms(t),
        &pkt_connect("dup-id", true, 0, None, None),
    );
    t += 10.0;
    assert_eq!(old.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
    let prev = disconn_reasons(&air.seen).len();
    t += 15.0;
    let mut neu = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 410);
    t += 10.0;
    neu.send(
        &mut net,
        &mut air,
        ms(t),
        &pkt_connect("dup-id", true, 0, None, None),
    );
    t += 10.0;
    assert_eq!(neu.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
    let _ = old.drain(&mut net, &mut air, ms(t + 5.0));
    assert!(old.got_fin);
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["takeover"]);
    t += 10.0;
    old.send_rst(&mut net, &mut air, ms(t));
    neu.send(&mut net, &mut air, ms(t + 5.0), &pkt_disconnect());
    let _ = neu.drain(&mut net, &mut air, ms(t + 15.0));
    neu.send_rst(&mut net, &mut air, ms(t + 20.0));
    t += 25.0;

    let pre_connect_cases: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (pkt_pingreq(), vec![]),
        (
            frame(
                0x10,
                &[0, 4, b'M', b'Q', b'T', b'T', 4, 0x03, 0, 10, 0, 1, b'a'],
            ),
            vec![],
        ),
        (
            frame(
                0x10,
                &[0, 4, b'M', b'Q', b'T', b'T', 5, 0x02, 0, 10, 0, 0, 1, b'a'],
            ),
            vec![0x20, 0x02, 0, 1],
        ),
        (
            pkt_connect("", false, 10, None, None),
            vec![0x20, 0x02, 0, 2],
        ),
    ];
    for (idx, (pkt, want_reply)) in pre_connect_cases.into_iter().enumerate() {
        t += 15.0;
        let mut c = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 500 + idx as u32);
        let prev = disconn_reasons(&air.seen).len();
        t += 10.0;
        c.send(&mut net, &mut air, ms(t), &pkt);
        t += 10.0;
        assert_eq!(c.drain(&mut net, &mut air, ms(t)), want_reply);
        assert!(c.got_fin, "pre-connect protocol error {idx} must close TCP");
        assert_eq!(
            &disconn_reasons(&air.seen)[prev..],
            ["protocol_error"],
            "pre-connect protocol error {idx} must emit mqtt_disconn"
        );
        t += 5.0;
        c.send_rst(&mut net, &mut air, ms(t));
    }

    for (idx, bad_pkt) in [
        pkt_subscribe(1, &[("sport/tennis#", 0)]),
        pkt_connect("again", true, 0, None, None),
    ]
    .into_iter()
    .enumerate()
    {
        t += 15.0;
        let mut c = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 600 + idx as u32);
        t += 10.0;
        c.send(
            &mut net,
            &mut air,
            ms(t),
            &pkt_connect(&format!("perr-{idx}"), true, 0, None, None),
        );
        t += 10.0;
        assert_eq!(c.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);
        let prev = disconn_reasons(&air.seen).len();
        t += 10.0;
        c.send(&mut net, &mut air, ms(t), &bad_pkt);
        t += 10.0;
        assert!(c.drain(&mut net, &mut air, ms(t)).is_empty());
        assert!(c.got_fin);
        assert_eq!(&disconn_reasons(&air.seen)[prev..], ["protocol_error"]);
        t += 5.0;
        c.send_rst(&mut net, &mut air, ms(t));
    }

    t += 15.0;
    let mut wide = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 700);
    t += 10.0;
    wide.send(
        &mut net,
        &mut air,
        ms(t),
        &pkt_connect(
            "wide",
            true,
            0,
            Some(("will/wide", b"too-big", 0, true)),
            None,
        ),
    );
    t += 10.0;
    assert_eq!(wide.drain(&mut net, &mut air, ms(t)), [0x20, 0x02, 0, 0]);

    let prev = disconn_reasons(&air.seen).len();
    t += 5.0;
    wide.send(&mut net, &mut air, ms(t), &[0x30, 0xff, 0xff, 0x7f]);
    t += 5.0;
    assert!(wide.drain(&mut net, &mut air, ms(t)).is_empty());
    assert!(!wide.got_fin);

    let chunk = vec![0x5a_u8; 1400];
    let mut sent = 0usize;
    while sent < 300_000 && !wide.got_fin {
        t += 2.0;
        wide.send(&mut net, &mut air, ms(t), &chunk);
        t += 2.0;
        let _ = wide.drain(&mut net, &mut air, ms(t));
        sent += chunk.len();
    }
    assert!(wide.got_fin, "frame exceeding 256 KiB must close TCP");
    assert!(
        sent > 256 * 1024 && sent <= 256 * 1024 + chunk.len(),
        "expected close right past 256 KiB, sent {sent} body bytes"
    );
    assert_eq!(net.mqtt_retained("will/wide"), Some(&b"too-big"[..]));
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["packet_too_large"]);
    t += 5.0;
    wide.send_rst(&mut net, &mut air, ms(t));

    t += 15.0;
    let mut pre_wide = MqttClient::open(&mut net, &mut air, ms(t), next_port(), 800);
    let prev = disconn_reasons(&air.seen).len();
    t += 5.0;
    pre_wide.send(&mut net, &mut air, ms(t), &[0x10, 0xff, 0xff, 0x7f]);
    let mut sent = 0usize;
    while sent < 300_000 && !pre_wide.got_fin {
        t += 2.0;
        pre_wide.send(&mut net, &mut air, ms(t), &chunk);
        t += 2.0;
        let _ = pre_wide.drain(&mut net, &mut air, ms(t));
        sent += chunk.len();
    }
    assert!(pre_wide.got_fin);
    assert_eq!(&disconn_reasons(&air.seen)[prev..], ["packet_too_large"]);
}

#[test]
fn overlapping_subscribe_retained_replace_clear_resubscribe_and_will_retain() {
    let mut net = mqtt_net(MqttConfig::new());
    let mut air = Air::new(Script::default());
    join_open(&mut net, &mut air);

    let mut pubr = MqttClient::open(&mut net, &mut air, ms(30.0), 49801, 100);
    pubr.send(
        &mut net,
        &mut air,
        ms(40.0),
        &pkt_connect("ret", true, 0, Some(("status/ret", b"gone", 1, true)), None),
    );
    assert_eq!(pubr.drain(&mut net, &mut air, ms(50.0)), [0x20, 0x02, 0, 0]);

    pubr.send(
        &mut net,
        &mut air,
        ms(60.0),
        &pkt_publish("room/light", b"on", 1, true, false, Some(1)),
    );
    assert_eq!(pubr.drain(&mut net, &mut air, ms(70.0)), [0x40, 0x02, 0, 1]);
    assert_eq!(net.mqtt_retained("room/light"), Some(&b"on"[..]));

    // Overlapping multi-filter SUBSCRIBE behaves as a sequence of SUBSCRIBEs (`[MQTT-3.8.4-4]`),
    // delivering the retained message once per matching filter (`[MQTT-3.3.1-6]`).
    let mut sub = MqttClient::open(&mut net, &mut air, ms(80.0), 49802, 200);
    sub.send(
        &mut net,
        &mut air,
        ms(90.0),
        &pkt_connect("rsub", true, 0, None, None),
    );
    assert_eq!(sub.drain(&mut net, &mut air, ms(100.0)), [0x20, 0x02, 0, 0]);
    sub.send(
        &mut net,
        &mut air,
        ms(110.0),
        &pkt_subscribe(1, &[("room/#", 1), ("room/light", 0)]),
    );
    let raw = sub.drain(&mut net, &mut air, ms(125.0));
    assert_eq!(&raw[..6], &[0x90, 0x04, 0, 1, 1, 0]);
    let retained = decode_server_publishes(&raw[6..]);
    assert_eq!(
        retained,
        vec![
            DecodedPublish {
                topic: "room/light".into(),
                payload: b"on".to_vec(),
                qos: 1,
                retain: true,
                dup: false,
                pid: Some(1),
            },
            DecodedPublish {
                topic: "room/light".into(),
                payload: b"on".to_vec(),
                qos: 0,
                retain: true,
                dup: false,
                pid: None,
            },
        ]
    );

    pubr.send(
        &mut net,
        &mut air,
        ms(135.0),
        &pkt_publish("room/light", b"off", 0, true, false, None),
    );
    let _ = pubr.drain(&mut net, &mut air, ms(145.0));
    let live = decode_server_publishes(&sub.drain(&mut net, &mut air, ms(155.0)));
    assert_eq!(
        live,
        vec![DecodedPublish {
            topic: "room/light".into(),
            payload: b"off".to_vec(),
            qos: 0,
            retain: false,
            dup: false,
            pid: None,
        }]
    );
    assert_eq!(net.mqtt_retained("room/light"), Some(&b"off"[..]));

    sub.send(
        &mut net,
        &mut air,
        ms(165.0),
        &pkt_unsubscribe(2, &["room/#", "room/light"]),
    );
    assert_eq!(sub.drain(&mut net, &mut air, ms(175.0)), [0xb0, 0x02, 0, 2]);
    sub.send(
        &mut net,
        &mut air,
        ms(185.0),
        &pkt_subscribe(3, &[("room/light", 1)]),
    );
    let raw = sub.drain(&mut net, &mut air, ms(195.0));
    assert_eq!(&raw[..5], &[0x90, 0x03, 0, 3, 1]);
    let again = decode_server_publishes(&raw[5..]);
    assert_eq!(
        again,
        vec![DecodedPublish {
            topic: "room/light".into(),
            payload: b"off".to_vec(),
            qos: 0,
            retain: true,
            dup: false,
            pid: None,
        }]
    );

    pubr.send(
        &mut net,
        &mut air,
        ms(205.0),
        &pkt_publish("room/light", b"", 0, true, false, None),
    );
    let _ = pubr.drain(&mut net, &mut air, ms(215.0));
    assert!(net.mqtt_retained("room/light").is_none());
    assert_eq!(net.mqtt_topic("room/light"), Some(&b""[..]));
    let cleared = decode_server_publishes(&sub.drain(&mut net, &mut air, ms(225.0)));
    assert_eq!(
        cleared,
        vec![DecodedPublish {
            topic: "room/light".into(),
            payload: vec![],
            qos: 0,
            retain: false,
            dup: false,
            pid: None,
        }]
    );

    let mut late = MqttClient::open(&mut net, &mut air, ms(235.0), 49803, 300);
    late.send(
        &mut net,
        &mut air,
        ms(245.0),
        &pkt_connect("late", true, 0, None, None),
    );
    assert_eq!(
        late.drain(&mut net, &mut air, ms(255.0)),
        [0x20, 0x02, 0, 0]
    );
    late.send(
        &mut net,
        &mut air,
        ms(265.0),
        &pkt_subscribe(1, &[("room/light", 1)]),
    );
    assert_eq!(
        late.drain(&mut net, &mut air, ms(275.0)),
        [0x90, 0x03, 0, 1, 1]
    );

    pubr.send(&mut net, &mut air, ms(285.0), &pkt_disconnect());
    let _ = pubr.drain(&mut net, &mut air, ms(295.0));
    assert!(pubr.got_fin);
    assert!(net.mqtt_retained("status/ret").is_none());

    let mut dying = MqttClient::open(&mut net, &mut air, ms(305.0), 49804, 400);
    dying.send(
        &mut net,
        &mut air,
        ms(315.0),
        &pkt_connect(
            "dying",
            true,
            0,
            Some(("status/ret", b"gone", 1, true)),
            None,
        ),
    );
    assert_eq!(
        dying.drain(&mut net, &mut air, ms(325.0)),
        [0x20, 0x02, 0, 0]
    );
    late.send(
        &mut net,
        &mut air,
        ms(335.0),
        &pkt_subscribe(2, &[("status/#", 1)]),
    );
    assert_eq!(
        late.drain(&mut net, &mut air, ms(345.0)),
        [0x90, 0x03, 0, 2, 1]
    );
    dying.send_fin(&mut net, &mut air, ms(355.0));
    let will_live = decode_server_publishes(&late.drain(&mut net, &mut air, ms(370.0)));
    assert_eq!(
        will_live,
        vec![DecodedPublish {
            topic: "status/ret".into(),
            payload: b"gone".to_vec(),
            qos: 1,
            retain: false,
            dup: false,
            pid: Some(1),
        }]
    );
    assert_eq!(net.mqtt_retained("status/ret"), Some(&b"gone"[..]));

    let mut neu = MqttClient::open(&mut net, &mut air, ms(380.0), 49805, 500);
    neu.send(
        &mut net,
        &mut air,
        ms(390.0),
        &pkt_connect("neu", true, 0, None, None),
    );
    assert_eq!(neu.drain(&mut net, &mut air, ms(400.0)), [0x20, 0x02, 0, 0]);
    neu.send(
        &mut net,
        &mut air,
        ms(410.0),
        &pkt_subscribe(1, &[("status/ret", 0)]),
    );
    let raw = neu.drain(&mut net, &mut air, ms(425.0));
    assert_eq!(&raw[..5], &[0x90, 0x03, 0, 1, 0]);
    let will_ret = decode_server_publishes(&raw[5..]);
    assert_eq!(
        will_ret,
        vec![DecodedPublish {
            topic: "status/ret".into(),
            payload: b"gone".to_vec(),
            qos: 0,
            retain: true,
            dup: false,
            pid: None,
        }]
    );
}
