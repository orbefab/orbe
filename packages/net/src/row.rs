//! What the network did, one row of `net.jsonl` each.

use std::fmt::Write;
use std::net::Ipv4Addr;

use orbe_model::Time;

use crate::tls::{AlertLevel, TlsAlert};
use crate::{HttpScheme, Mac};

/// One thing the network did, at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub at: Time,
    pub event: Event,
}

/// Which side ended an authentication or an association.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Ap,
    Station,
}

/// Why an MQTT session ended or the broker closed a client connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MqttDisconnReason {
    /// The client sent a clean MQTT DISCONNECT packet (`"disconnect"`).
    Disconnect,
    /// The client closed or reset TCP without sending MQTT DISCONNECT (`"tcp_close"`).
    TcpClose,
    /// The client sent a malformed packet, invalid topic or filter, rejected CONNECT, or
    /// violated packet ordering (`"protocol_error"`).
    ProtocolError,
    /// Buffered undecoded RX bytes exceeded the broker's 256 KiB per-connection limit
    /// (`"packet_too_large"`).
    PacketTooLarge,
    /// No packet arrived within 1.5x the client's keep-alive interval (`"keep_alive_timeout"`).
    KeepAliveTimeout,
    /// Another client completed CONNECT with the same ClientId (`"takeover"`).
    Takeover,
    /// The client's CONNECT asked for a session kept across connections, CleanSession 0, which
    /// the broker does not keep (`"persistent_session"`).
    PersistentSession,
}

/// What happened. `sta` is a station's address, or `ff:ff:ff:ff:ff:ff` for a frame to every
/// station. Status and reason codes are IEEE 802.11-2020's (Tables 9-50 and 9-49).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The access point came up and beacons.
    Up,
    /// The access point went down. It forgets every station and stops beaconing.
    Down,
    /// It answered an Authentication frame with `status`.
    Auth {
        sta: Mac,
        status: u16,
    },
    /// It answered an Association or Reassociation Request with `status`, and `aid` when it
    /// associated the station.
    Assoc {
        sta: Mac,
        status: u16,
        aid: Option<u16>,
    },
    Deauth {
        sta: Mac,
        reason: u16,
        by: By,
    },
    Disassoc {
        sta: Mac,
        reason: u16,
        by: By,
    },
    /// A station finished the 4-way handshake and holds its keys.
    Handshake {
        sta: Mac,
    },
    /// It declined a station's ADDBA Request for traffic identifier `tid`.
    AddbaDeclined {
        sta: Mac,
        tid: u8,
    },
    /// A station went into power save. The access point holds its frames.
    Doze {
        sta: Mac,
    },
    /// A station left power save.
    Wake {
        sta: Mac,
    },
    /// No station acknowledged a frame the access point sent it.
    Lost {
        sta: Mac,
    },
    /// The access point dropped a frame to the station (no room, no keys, or its association
    /// ended).
    Dropped {
        sta: Mac,
    },
    /// The router's DHCP server acknowledged the station's lease of `ip`.
    DhcpAck {
        sta: Mac,
        ip: Ipv4Addr,
    },
    /// The router's DHCP server refused the station's request for `ip`.
    DhcpNak {
        sta: Mac,
        ip: Ipv4Addr,
    },
    /// The router's DNS server answered a query for a name it serves, with `answer` when the
    /// query asked for its address. `name` is in the text form of RFC 1035 5.1.
    Dns {
        sta: Mac,
        name: String,
        answer: Option<Ipv4Addr>,
    },
    /// The router's DNS server answered a query for a name it does not serve with NXDOMAIN.
    NxDomain {
        sta: Mac,
        name: String,
    },
    /// The router dropped an ARP Request or an IPv4 datagram from the station for `ip`, an
    /// address no host on the network answers. The router answers its own address and forwards
    /// nothing.
    Unreachable {
        sta: Mac,
        ip: Ipv4Addr,
    },
    /// A station that took no lease in its association sent from `ip`, a host address of the
    /// subnet, so it holds that address as one its firmware set, and has joined with it.
    StaticIp {
        sta: Mac,
        ip: Ipv4Addr,
    },
    /// The router's SNTP server sent the station the time, `utc_ms` milliseconds from
    /// 1970-01-01T00:00:00Z, rounded down.
    Sntp {
        sta: Mac,
        utc_ms: u64,
    },
    /// A station completed an MQTT 3.1.1 CONNECT handshake.
    MqttConn {
        sta: Mac,
        client_id: String,
    },
    /// A station subscribed to an MQTT topic filter.
    MqttSub {
        sta: Mac,
        topic: String,
    },
    /// A station unsubscribed from an MQTT topic filter.
    MqttUnsub {
        sta: Mac,
        topic: String,
    },
    /// An MQTT PUBLISH arrived from a station (`sta: Some`) or the broker (`sta: None`).
    MqttPub {
        sta: Option<Mac>,
        topic: String,
        payload: Vec<u8>,
        retain: bool,
    },
    /// The MQTT broker answered a station's PINGREQ with PINGRESP.
    MqttPing {
        sta: Mac,
    },
    /// A station's MQTT session ended or the broker closed its connection.
    MqttDisconn {
        sta: Mac,
        reason: MqttDisconnReason,
    },
    /// The router's HTTP responder answered a request from `sta`.
    Http {
        sta: Mac,
        scheme: HttpScheme,
        method: String,
        host: String,
        path: String,
        status: u16,
        body: String,
    },
    /// A TLS alert on the router's HTTPS port, sent by the station or by the router (`by` is
    /// the access point), for `host`, the name the station's `server_name` asked for, or empty.
    /// A `close_notify` makes no row.
    TlsAlert {
        sta: Mac,
        host: String,
        by: By,
        level: AlertLevel,
        alert: TlsAlert,
    },
}

impl Event {
    /// The station this row is about, when it names one. A broker publish has none.
    pub fn sta(&self) -> Option<Mac> {
        match self {
            Event::Up | Event::Down => None,
            Event::Auth { sta, .. }
            | Event::Assoc { sta, .. }
            | Event::Deauth { sta, .. }
            | Event::Disassoc { sta, .. }
            | Event::Handshake { sta, .. }
            | Event::AddbaDeclined { sta, .. }
            | Event::Doze { sta, .. }
            | Event::Wake { sta, .. }
            | Event::Lost { sta, .. }
            | Event::Dropped { sta, .. }
            | Event::DhcpAck { sta, .. }
            | Event::DhcpNak { sta, .. }
            | Event::Dns { sta, .. }
            | Event::NxDomain { sta, .. }
            | Event::Unreachable { sta, .. }
            | Event::StaticIp { sta, .. }
            | Event::Sntp { sta, .. }
            | Event::MqttConn { sta, .. }
            | Event::MqttSub { sta, .. }
            | Event::MqttUnsub { sta, .. }
            | Event::MqttPing { sta }
            | Event::MqttDisconn { sta, .. }
            | Event::Http { sta, .. }
            | Event::TlsAlert { sta, .. } => Some(*sta),
            Event::MqttPub { sta, .. } => *sta,
        }
    }
}

impl Row {
    /// The row as one line of JSON, without the newline: `t_ps`, `event`, then the event's
    /// fields in a fixed order.
    pub fn json(&self) -> String {
        let mut out = format!("{{\"t_ps\":{},\"event\":", self.at.as_ps());
        let by = |by: By| match by {
            By::Ap => "ap",
            By::Station => "station",
        };
        let mqtt_reason = |reason: MqttDisconnReason| match reason {
            MqttDisconnReason::Disconnect => "disconnect",
            MqttDisconnReason::TcpClose => "tcp_close",
            MqttDisconnReason::ProtocolError => "protocol_error",
            MqttDisconnReason::PacketTooLarge => "packet_too_large",
            MqttDisconnReason::KeepAliveTimeout => "keep_alive_timeout",
            MqttDisconnReason::Takeover => "takeover",
            MqttDisconnReason::PersistentSession => "persistent_session",
        };
        let _ = match &self.event {
            Event::Up => write!(out, "\"ap_up\""),
            Event::Down => write!(out, "\"ap_down\""),
            Event::Auth { sta, status } => {
                write!(out, "\"auth\",\"sta\":\"{sta}\",\"status\":{status}")
            }
            Event::Assoc { sta, status, aid } => write!(
                out,
                "\"assoc\",\"sta\":\"{sta}\",\"status\":{status},\"aid\":"
            )
            .and_then(|()| match aid {
                Some(aid) => write!(out, "{aid}"),
                None => write!(out, "null"),
            }),
            Event::Deauth {
                sta,
                reason,
                by: who,
            } => write!(
                out,
                "\"deauth\",\"sta\":\"{sta}\",\"reason\":{reason},\"by\":\"{}\"",
                by(*who)
            ),
            Event::Disassoc {
                sta,
                reason,
                by: who,
            } => write!(
                out,
                "\"disassoc\",\"sta\":\"{sta}\",\"reason\":{reason},\"by\":\"{}\"",
                by(*who)
            ),
            Event::AddbaDeclined { sta, tid } => {
                write!(out, "\"addba_declined\",\"sta\":\"{sta}\",\"tid\":{tid}")
            }
            Event::Handshake { sta } => write!(out, "\"handshake\",\"sta\":\"{sta}\""),
            Event::Doze { sta } => write!(out, "\"doze\",\"sta\":\"{sta}\""),
            Event::Wake { sta } => write!(out, "\"wake\",\"sta\":\"{sta}\""),
            Event::Lost { sta } => write!(out, "\"lost\",\"sta\":\"{sta}\""),
            Event::Dropped { sta } => write!(out, "\"dropped\",\"sta\":\"{sta}\""),
            Event::DhcpAck { sta, ip } => {
                write!(out, "\"dhcp_ack\",\"sta\":\"{sta}\",\"ip\":\"{ip}\"")
            }
            Event::DhcpNak { sta, ip } => {
                write!(out, "\"dhcp_nak\",\"sta\":\"{sta}\",\"ip\":\"{ip}\"")
            }
            Event::Dns { sta, name, answer } => write!(
                out,
                "\"dns\",\"sta\":\"{sta}\",\"name\":\"{}\",\"answer\":",
                json_text(name)
            )
            .and_then(|()| match answer {
                Some(ip) => write!(out, "\"{ip}\""),
                None => write!(out, "null"),
            }),
            Event::NxDomain { sta, name } => write!(
                out,
                "\"nxdomain\",\"sta\":\"{sta}\",\"name\":\"{}\"",
                json_text(name)
            ),
            Event::Unreachable { sta, ip } => {
                write!(out, "\"unreachable\",\"sta\":\"{sta}\",\"ip\":\"{ip}\"")
            }
            Event::StaticIp { sta, ip } => {
                write!(out, "\"static_ip\",\"sta\":\"{sta}\",\"ip\":\"{ip}\"")
            }
            Event::Sntp { sta, utc_ms } => write!(
                out,
                "\"sntp\",\"sta\":\"{sta}\",\"sent\":\"{}\"",
                utc(*utc_ms)
            ),
            Event::MqttConn { sta, client_id } => write!(
                out,
                "\"mqtt_conn\",\"sta\":\"{sta}\",\"client_id\":\"{}\"",
                json_text(client_id)
            ),
            Event::MqttSub { sta, topic } => write!(
                out,
                "\"mqtt_sub\",\"sta\":\"{sta}\",\"topic\":\"{}\"",
                json_text(topic)
            ),
            Event::MqttUnsub { sta, topic } => write!(
                out,
                "\"mqtt_unsub\",\"sta\":\"{sta}\",\"topic\":\"{}\"",
                json_text(topic)
            ),
            Event::MqttPub {
                sta,
                topic,
                payload,
                retain,
            } => write!(out, "\"mqtt_pub\",\"sta\":").and_then(|()| {
                match sta {
                    Some(sta) => write!(out, "\"{sta}\""),
                    None => write!(out, "null"),
                }
                .and_then(|()| {
                    let text = String::from_utf8_lossy(payload);
                    write!(
                        out,
                        ",\"topic\":\"{}\",\"payload\":\"{}\",\"retain\":{retain}",
                        json_text(topic),
                        json_text(&text)
                    )
                })
            }),
            Event::MqttPing { sta } => write!(out, "\"mqtt_ping\",\"sta\":\"{sta}\""),
            Event::MqttDisconn { sta, reason } => write!(
                out,
                "\"mqtt_disconn\",\"sta\":\"{sta}\",\"reason\":\"{}\"",
                mqtt_reason(*reason)
            ),
            Event::Http {
                sta,
                scheme,
                method,
                host,
                path,
                status,
                body,
            } => write!(
                out,
                "\"http\",\"sta\":\"{sta}\",\"scheme\":\"{}\",\"method\":\"{}\",\"host\":\"{}\",\"path\":\"{}\",\"status\":{status},\"body\":\"{}\"",
                scheme.as_str(),
                json_text(method),
                json_text(host),
                json_text(path),
                json_text(body),
            ),
            Event::TlsAlert {
                sta,
                host,
                by: side,
                level,
                alert,
            } => {
                let _ = write!(
                    out,
                    "\"tls_alert\",\"sta\":\"{sta}\",\"host\":\"{}\",\"by\":\"{}\",\"level\":\"{}\",\"alert\":",
                    json_text(host),
                    by(*side),
                    level.as_str(),
                );
                match alert.name() {
                    Some(name) => write!(out, "\"{name}\""),
                    None => write!(out, "{}", alert.0),
                }
            }
        };
        out.push('}');
        out
    }
}

/// `text` inside a JSON string: a quote, a backslash and a control character escaped.
fn json_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\u{0}'..='\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            _ => out.push(c),
        }
    }
    out
}

/// `ms` milliseconds from 1970-01-01T00:00:00Z as an RFC 3339 UTC time with milliseconds, by
/// the proleptic Gregorian calendar.
fn utc(ms: u64) -> String {
    let (days, ms) = (ms / 86_400_000, ms % 86_400_000);
    // Days from 0000-03-01, in 400-year eras of 146097 days, with March first in each year so
    // that the leap day ends it.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = era * 400 + yoe + u64::from(month <= 2);
    let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{ms:03}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    const STA: Mac = Mac([0x00, 0x0d, 0x93, 0x82, 0x36, 0x3a]);

    fn json(event: Event) -> String {
        Row {
            at: Time::from_ps(12),
            event,
        }
        .json()
    }

    #[test]
    fn each_row_is_one_json_object_with_its_fields_in_order() {
        assert_eq!(json(Event::Up), r#"{"t_ps":12,"event":"ap_up"}"#);
        assert_eq!(json(Event::Down), r#"{"t_ps":12,"event":"ap_down"}"#);
        assert_eq!(
            json(Event::Auth {
                sta: STA,
                status: 0
            }),
            r#"{"t_ps":12,"event":"auth","sta":"00:0d:93:82:36:3a","status":0}"#
        );
        assert_eq!(
            json(Event::Assoc {
                sta: STA,
                status: 0,
                aid: Some(1)
            }),
            r#"{"t_ps":12,"event":"assoc","sta":"00:0d:93:82:36:3a","status":0,"aid":1}"#
        );
        assert_eq!(
            json(Event::Assoc {
                sta: STA,
                status: 41,
                aid: None
            }),
            r#"{"t_ps":12,"event":"assoc","sta":"00:0d:93:82:36:3a","status":41,"aid":null}"#
        );
        assert_eq!(
            json(Event::Deauth {
                sta: Mac::BROADCAST,
                reason: 3,
                by: By::Ap
            }),
            r#"{"t_ps":12,"event":"deauth","sta":"ff:ff:ff:ff:ff:ff","reason":3,"by":"ap"}"#
        );
        assert_eq!(
            json(Event::Disassoc {
                sta: STA,
                reason: 8,
                by: By::Station
            }),
            r#"{"t_ps":12,"event":"disassoc","sta":"00:0d:93:82:36:3a","reason":8,"by":"station"}"#
        );
        assert_eq!(
            json(Event::AddbaDeclined { sta: STA, tid: 6 }),
            r#"{"t_ps":12,"event":"addba_declined","sta":"00:0d:93:82:36:3a","tid":6}"#
        );
        for (event, name) in [
            (Event::Handshake { sta: STA }, "handshake"),
            (Event::Doze { sta: STA }, "doze"),
            (Event::Wake { sta: STA }, "wake"),
            (Event::Lost { sta: STA }, "lost"),
            (Event::Dropped { sta: STA }, "dropped"),
        ] {
            assert_eq!(
                json(event),
                format!(r#"{{"t_ps":12,"event":"{name}","sta":"00:0d:93:82:36:3a"}}"#)
            );
        }
        let ip = Ipv4Addr::new(192, 168, 1, 100);
        assert_eq!(
            json(Event::DhcpAck { sta: STA, ip }),
            r#"{"t_ps":12,"event":"dhcp_ack","sta":"00:0d:93:82:36:3a","ip":"192.168.1.100"}"#
        );
        assert_eq!(
            json(Event::DhcpNak { sta: STA, ip }),
            r#"{"t_ps":12,"event":"dhcp_nak","sta":"00:0d:93:82:36:3a","ip":"192.168.1.100"}"#
        );
        assert_eq!(
            json(Event::Dns {
                sta: STA,
                name: "pool.ntp.org".into(),
                answer: Some(Ipv4Addr::new(192, 168, 1, 1))
            }),
            r#"{"t_ps":12,"event":"dns","sta":"00:0d:93:82:36:3a","name":"pool.ntp.org","answer":"192.168.1.1"}"#
        );
        assert_eq!(
            json(Event::Dns {
                sta: STA,
                name: "pool.ntp.org".into(),
                answer: None
            }),
            r#"{"t_ps":12,"event":"dns","sta":"00:0d:93:82:36:3a","name":"pool.ntp.org","answer":null}"#
        );
        assert_eq!(
            json(Event::NxDomain {
                sta: STA,
                name: r#"a"b\000.c"#.into()
            }),
            r#"{"t_ps":12,"event":"nxdomain","sta":"00:0d:93:82:36:3a","name":"a\"b\\000.c"}"#
        );
        assert_eq!(
            json(Event::Sntp {
                sta: STA,
                utc_ms: 1_773_480_362_090
            }),
            r#"{"t_ps":12,"event":"sntp","sta":"00:0d:93:82:36:3a","sent":"2026-03-14T09:26:02.090Z"}"#
        );
        assert_eq!(
            json(Event::MqttConn {
                sta: STA,
                client_id: "esp32-relay".into()
            }),
            r#"{"t_ps":12,"event":"mqtt_conn","sta":"00:0d:93:82:36:3a","client_id":"esp32-relay"}"#
        );
        assert_eq!(
            json(Event::MqttSub {
                sta: STA,
                topic: "cmd/#".into()
            }),
            r#"{"t_ps":12,"event":"mqtt_sub","sta":"00:0d:93:82:36:3a","topic":"cmd/#"}"#
        );
        assert_eq!(
            json(Event::MqttUnsub {
                sta: STA,
                topic: "cmd/#".into()
            }),
            r#"{"t_ps":12,"event":"mqtt_unsub","sta":"00:0d:93:82:36:3a","topic":"cmd/#"}"#
        );
        assert_eq!(
            json(Event::MqttPub {
                sta: Some(STA),
                topic: "state/relay".into(),
                payload: b"on".to_vec(),
                retain: false,
            }),
            r#"{"t_ps":12,"event":"mqtt_pub","sta":"00:0d:93:82:36:3a","topic":"state/relay","payload":"on","retain":false}"#
        );
        assert_eq!(
            json(Event::MqttPub {
                sta: None,
                topic: "cmd/relay".into(),
                payload: b"off".to_vec(),
                retain: true,
            }),
            r#"{"t_ps":12,"event":"mqtt_pub","sta":null,"topic":"cmd/relay","payload":"off","retain":true}"#
        );
        assert_eq!(
            json(Event::MqttPing { sta: STA }),
            r#"{"t_ps":12,"event":"mqtt_ping","sta":"00:0d:93:82:36:3a"}"#
        );
        for (reason, name) in [
            (MqttDisconnReason::Disconnect, "disconnect"),
            (MqttDisconnReason::TcpClose, "tcp_close"),
            (MqttDisconnReason::ProtocolError, "protocol_error"),
            (MqttDisconnReason::PacketTooLarge, "packet_too_large"),
            (MqttDisconnReason::KeepAliveTimeout, "keep_alive_timeout"),
            (MqttDisconnReason::Takeover, "takeover"),
            (MqttDisconnReason::PersistentSession, "persistent_session"),
        ] {
            assert_eq!(
                json(Event::MqttDisconn { sta: STA, reason }),
                format!(
                    r#"{{"t_ps":12,"event":"mqtt_disconn","sta":"00:0d:93:82:36:3a","reason":"{name}"}}"#
                )
            );
        }
        assert_eq!(
            json(Event::Http {
                sta: STA,
                scheme: HttpScheme::Http,
                method: "POST".into(),
                host: "plain.orbe.test".into(),
                path: "/readings".into(),
                status: 201,
                body: r#"{"temp":25.0}"#.into(),
            }),
            r#"{"t_ps":12,"event":"http","sta":"00:0d:93:82:36:3a","scheme":"http","method":"POST","host":"plain.orbe.test","path":"/readings","status":201,"body":"{\"temp\":25.0}"}"#
        );
    }

    #[test]
    fn utc_times_follow_the_gregorian_calendar() {
        for (ms, want) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_767_225_599_999, "2025-12-31T23:59:59.999Z"),
            (1_767_225_600_000, "2026-01-01T00:00:00.000Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00.000Z"),
            (2_085_978_496_000, "2036-02-07T06:28:16.000Z"),
        ] {
            assert_eq!(utc(ms), want);
        }
        assert_eq!(json_text("\u{1}x"), "\\u0001x");
    }
}
