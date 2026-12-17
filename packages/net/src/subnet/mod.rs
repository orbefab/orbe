//! The subnet behind the access point. A station's MSDUs come in after IEEE 802.2 LLC/SNAP
//! (RFC 1042), and the router answers ARP for its address (RFC 826), leases addresses over
//! DHCP (RFC 2131), answers pings (RFC 792), serves DNS (RFC 1035) and SNTP (RFC 4330), and
//! terminates server-side TCP (RFC 9293) on configured listening ports, HTTP on port 80 and
//! HTTPS on port 443. Anything else is dropped.

mod dhcp;
mod dns;
mod https;
pub(crate) mod mqtt;
mod sntp;
pub(crate) mod tcp;

use std::net::Ipv4Addr;
use std::sync::Arc;

use orbe_model::Time;

use crate::http::{self, HttpConn, HttpRecord, HttpScheme, HttpTable};
use crate::rsn::LLC_SNAP;
use crate::tls::LeafCerts;
use crate::tls::server::TlsCtx;
use crate::{Event, Mac};

pub use https::HANDSHAKE_TIMEOUT_PS;
pub use mqtt::{MQTT_PORT, MqttClientInfo, MqttConfig, MqttPublishError};
pub use tcp::{TcpId, TcpPeer};

const IPV4: u16 = 0x0800;
const ARP: u16 = 0x0806;

const ICMP: u8 = 1;
const UDP: u8 = 17;

const DHCP_SERVER: u16 = 67;
const DHCP_CLIENT: u16 = 68;
const DNS: u16 = 53;
const NTP: u16 = 123;

/// The last second a row can write, 9999-12-31T23:59:59Z, in seconds from 1970: RFC 3339 5.6
/// has a four-digit year.
const LAST_SECOND: u64 = 253_402_300_799;
/// The latest epoch, whose clock is still within [`LAST_SECOND`] at the end of the longest
/// run, 2^64 ps.
pub(crate) const MAX_EPOCH: u64 = LAST_SECOND - u64::MAX / 1_000_000_000_000;

/// The subnet behind the access point, which every copy of a network shares. Its router is the
/// gateway, the DHCP server, the DNS server and the SNTP server, at the access point's BSSID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Subnet {
    pub router: Ipv4Addr,
    pub mask: Ipv4Addr,
    /// The first address DHCP leases. Each station that asks takes the next one, and keeps it.
    pub first_lease: Ipv4Addr,
    /// How many addresses DHCP leases.
    pub leases: u16,
    /// The lease time DHCP gives, in seconds.
    pub lease_secs: u32,
    /// The names DNS answers with the router's address. Every other name is NXDOMAIN. Case
    /// does not matter.
    pub names: Vec<String>,
    /// The seconds from 1970-01-01T00:00:00Z the network's clock reads at time 0. At most
    /// 253383854055, so the clock stays before year 10000 for the longest run, 2^64 ps.
    pub epoch: u64,
}

impl Default for Subnet {
    /// `192.168.1.0/24` with the router at `.1`, 100 leases of a day from `.100`, the public
    /// time server names, and a clock that reads 2026-01-01T00:00:00Z at time 0.
    fn default() -> Subnet {
        let mut names = vec!["pool.ntp.org".to_string()];
        for zone in [
            "",
            "africa.",
            "asia.",
            "europe.",
            "north-america.",
            "oceania.",
            "south-america.",
        ] {
            if !zone.is_empty() {
                names.push(format!("{zone}pool.ntp.org"));
            }
            names.extend((0..4).map(|n| format!("{n}.{zone}pool.ntp.org")));
        }
        for name in [
            "time.nist.gov",
            "time.google.com",
            "time.cloudflare.com",
            "time.windows.com",
            "time.apple.com",
        ] {
            names.push(name.into());
        }
        Subnet {
            router: Ipv4Addr::new(192, 168, 1, 1),
            mask: Ipv4Addr::new(255, 255, 255, 0),
            first_lease: Ipv4Addr::new(192, 168, 1, 100),
            leases: 100,
            lease_secs: 86_400,
            names,
            epoch: 1_767_225_600,
        }
    }
}

impl Subnet {
    /// Whether its mask is contiguous, its leases are host addresses of its subnet apart from
    /// the router's, and its epoch is at most [`MAX_EPOCH`].
    pub(crate) fn is_valid(&self) -> bool {
        let mask = u32::from(self.mask);
        let net = u32::from(self.router) & mask;
        let host = |a: u32| a & mask == net && a != net && a != net | !mask;
        let first = u32::from(self.first_lease);
        let last = first.checked_add(u32::from(self.leases)).map(|end| end - 1);
        mask.leading_ones() + mask.trailing_zeros() == 32
            && self.leases > 0
            && self.epoch <= MAX_EPOCH
            && host(u32::from(self.router))
            && last.is_some_and(|last| {
                host(first) && host(last) && !(first..=last).contains(&u32::from(self.router))
            })
    }

    /// The address of lease `index`.
    fn lease(&self, index: usize) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.first_lease) + index as u32)
    }

    fn broadcast(&self) -> Ipv4Addr {
        Ipv4Addr::from(u32::from(self.router) | !u32::from(self.mask))
    }

    /// Whether `ip` is a host address of the subnet other than the router's.
    fn station_host(&self, ip: Ipv4Addr) -> bool {
        let mask = u32::from(self.mask);
        let net = u32::from(self.router) & mask;
        let a = u32::from(ip);
        a & mask == net && a != net && a != net | !mask && ip != self.router
    }
}

/// The address a station sends from in `msdu`, from its LLC header on, when it is a host address
/// of `subnet` other than the router's: the sender address of an ARP packet, or the source of
/// an IPv4 datagram. A probe, from 0.0.0.0, names none, and nor does a DHCP client message,
/// such as a renewal a station sends from the address it leased before (RFC 2131 §4.3.2),
/// since a station asking the server for a lease is not holding an address of its own.
pub(crate) fn sender_address(subnet: &Subnet, msdu: &[u8]) -> Option<Ipv4Addr> {
    let (ethertype, body) = msdu
        .strip_prefix(&LLC_SNAP)
        .and_then(|rest| rest.split_first_chunk::<2>())?;
    let ip = match u16::from_be_bytes(*ethertype) {
        ARP => ipv4_at(body, 14)?,
        IPV4 => {
            let ip = Datagram::parse(body)?;
            let dhcp = ip.protocol == UDP
                && udp(&ip)
                    .is_some_and(|(sport, dport, _)| sport == DHCP_CLIENT && dport == DHCP_SERVER);
            if dhcp {
                return None;
            }
            ip.src
        }
        _ => return None,
    };
    subnet.station_host(ip).then_some(ip)
}

/// Appends `records` to `log`, copying a shared log only when there is something to add.
fn log_http(log: &mut Arc<Vec<HttpRecord>>, records: Vec<HttpRecord>) {
    if !records.is_empty() {
        Arc::make_mut(log).extend(records);
    }
}

/// Mutable per-run state of the subnet: DHCP leases, server-side TCP, HTTP responder state, and
/// optional MQTT broker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SubnetState {
    /// The station each DHCP lease went to, in the order of the leases. A station keeps its
    /// lease for good.
    pub(crate) leased: Vec<Mac>,
    pub(crate) tcp: tcp::Tcp,
    /// Active plain-HTTP connections on port 80.
    pub(crate) http_conns: Vec<(TcpId, HttpConn)>,
    /// Active HTTPS connections on port 443.
    pub(crate) https_conns: Vec<(TcpId, https::HttpsConn)>,
    /// How many HTTPS connections it has accepted. Each one's random values hash its number.
    pub(crate) https_accepted: u64,
    /// Completed HTTP exchanges, in chronological order. The state is copied on every landing,
    /// so clones share the log, and a request copies it once at most.
    pub(crate) http_log: Arc<Vec<HttpRecord>>,
    pub(crate) mqtt: Option<mqtt::Broker>,
}

/// Which subnet timer [`SubnetState::on_timeout`] fires, in tie order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Timer {
    Tcp,
    Http,
    Https,
    Mqtt,
}

/// One outgoing MSDU (from its LLC/SNAP header on) to a station.
pub(crate) struct Outgoing {
    pub(crate) sta: Mac,
    pub(crate) msdu: Vec<u8>,
}

/// Zero to N outgoing frames and zero to N rows produced by one MSDU, timer or listener call.
#[derive(Default)]
pub(crate) struct Outcome {
    pub(crate) frames: Vec<Outgoing>,
    pub(crate) rows: Vec<Event>,
}

impl SubnetState {
    pub(crate) fn new(
        tcp_ports: &[u16],
        listen_http: bool,
        listen_https: bool,
        mqtt: Option<&MqttConfig>,
    ) -> SubnetState {
        let mut state = SubnetState::default();
        for &port in tcp_ports {
            state.tcp.listen_app(port);
        }
        if listen_http {
            state.tcp.listen(http::HTTP_PORT);
        }
        if listen_https {
            state.tcp.listen(http::HTTPS_PORT);
        }
        if let Some(cfg) = mqtt
            && cfg.port != 0
        {
            let broker = mqtt::Broker::new(cfg);
            state.tcp.listen(broker.port());
            state.mqtt = Some(broker);
        }
        state
    }

    pub(crate) fn next_deadline(&self) -> Option<Time> {
        let tcp = self.tcp.next_deadline();
        let http = self.next_http_deadline();
        let https = self.next_https_deadline();
        let mqtt = self.mqtt.as_ref().and_then(mqtt::Broker::next_deadline);
        [tcp, http, https, mqtt].into_iter().flatten().min()
    }

    /// The earliest deadline among the open HTTPS connections.
    fn next_https_deadline(&self) -> Option<Time> {
        self.https_conns
            .iter()
            .filter_map(|(_, c)| c.deadline())
            .min()
    }

    /// The earliest deadline among the open plain-HTTP connections.
    fn next_http_deadline(&self) -> Option<Time> {
        self.http_conns
            .iter()
            .filter_map(|(_, c)| c.deadline())
            .min()
    }

    pub(crate) fn on_timeout(&mut self, at: Time, subnet: &Subnet) -> Outcome {
        let mut segs = Vec::new();
        let mut rows = Vec::new();
        // One call fires exactly one deadline: the earliest at or before `at` among TCP, HTTP,
        // HTTPS and MQTT, with ties going to TCP, then HTTP, then HTTPS, then MQTT.
        let fire = [
            (self.tcp.next_deadline(), Timer::Tcp),
            (self.next_http_deadline(), Timer::Http),
            (self.next_https_deadline(), Timer::Https),
            (
                self.mqtt.as_ref().and_then(mqtt::Broker::next_deadline),
                Timer::Mqtt,
            ),
        ]
        .into_iter()
        .filter_map(|(deadline, timer)| Some((deadline.filter(|&d| d <= at)?, timer)))
        .min()
        .map(|(_, timer)| timer);
        match fire {
            Some(Timer::Tcp) => {
                self.tcp.on_timeout(at, subnet.router, &mut segs);
                self.http_conns.retain(|(id, _)| self.tcp.is_open(*id));
                self.https_conns.retain(|(id, _)| self.tcp.is_open(*id));
                if let Some(broker) = &mut self.mqtt {
                    broker.poll(at, subnet.router, &mut self.tcp, &mut segs, &mut rows);
                }
                let mut outcome = wrap_tcp_segments(subnet.router, segs);
                outcome.rows = rows;
                return outcome;
            }
            Some(Timer::Http) => {
                if let Some(idx) = self
                    .http_conns
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (_, c))| c.deadline().map(|d| (d, i)))
                    .min_by_key(|&(d, _)| d)
                    .filter(|&(d, _)| d <= at)
                    .map(|(_, i)| i)
                {
                    let (id, conn) = &mut self.http_conns[idx];
                    let id = *id;
                    let out = conn.on_timeout();
                    if !out.bytes.is_empty() {
                        let _ = self.tcp.write(at, subnet.router, id, &out.bytes, &mut segs);
                    }
                    log_http(&mut self.http_log, out.records);
                    rows.extend(out.events);
                    if out.close {
                        self.tcp.close(at, subnet.router, id, &mut segs);
                    }
                }
            }
            Some(Timer::Https) => {
                if let Some(idx) = self
                    .https_conns
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (_, c))| c.deadline().map(|d| (d, i)))
                    .min_by_key(|&(d, _)| d)
                    .filter(|&(d, _)| d <= at)
                    .map(|(_, i)| i)
                {
                    let (id, conn) = &mut self.https_conns[idx];
                    let id = *id;
                    let out = conn.on_timeout();
                    self.https_output(at, subnet.router, id, out, &mut segs, &mut rows);
                }
            }
            Some(Timer::Mqtt) => {
                if let Some(broker) = &mut self.mqtt {
                    broker.on_timeout(at, subnet.router, &mut self.tcp, &mut segs, &mut rows);
                }
            }
            None => {}
        }
        self.http_conns
            .retain(|(id, conn)| self.tcp.is_open(*id) && !conn.is_closing());
        self.https_conns
            .retain(|(id, conn)| self.tcp.is_open(*id) && !conn.is_closing());
        let mut outcome = wrap_tcp_segments(subnet.router, segs);
        outcome.rows = rows;
        outcome
    }

    pub(crate) fn mqtt_publish(
        &mut self,
        at: Time,
        subnet: &Subnet,
        topic: &str,
        payload: &[u8],
        retain: bool,
    ) -> Result<Outcome, MqttPublishError> {
        let Some(broker) = &mut self.mqtt else {
            return Err(MqttPublishError::NotEnabled);
        };
        let mut segs = Vec::new();
        let mut rows = Vec::new();
        broker.publish_from_broker(
            at,
            subnet.router,
            &mut self.tcp,
            topic,
            payload,
            retain,
            &mut segs,
            &mut rows,
        )?;
        let mut outcome = wrap_tcp_segments(subnet.router, segs);
        outcome.rows = rows;
        Ok(outcome)
    }

    fn drive_http(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        http: &HttpTable,
        segs: &mut Vec<tcp::SegmentOut>,
        rows: &mut Vec<Event>,
    ) {
        if http.has_plain_hosts() {
            while let Some(id) = self.tcp.accept(http::HTTP_PORT) {
                if let Some(peer) = self.tcp.peer(id) {
                    self.http_conns
                        .push((id, HttpConn::new(peer.sta, HttpScheme::Http, at)));
                }
            }
        }
        for (id, conn) in &mut self.http_conns {
            let incoming = self.tcp.read(at, router, *id, segs);
            if !incoming.is_empty() {
                let out = conn.feed(at, http, &incoming);
                // Requests answered before the one that triggers a reset keep their answers
                // and records, so the reset follows them as it would on a split stream.
                if !out.bytes.is_empty() {
                    let _ = self.tcp.write(at, router, *id, &out.bytes, segs);
                }
                log_http(&mut self.http_log, out.records);
                rows.extend(out.events);
                if out.abort {
                    self.tcp.abort(router, *id, segs);
                    continue;
                }
                if out.close {
                    self.tcp.close(at, router, *id, segs);
                }
            }
            if !conn.is_closing() && self.tcp.peer_closed(*id) {
                let out = conn.on_eof();
                if !out.bytes.is_empty() {
                    let _ = self.tcp.write(at, router, *id, &out.bytes, segs);
                }
                log_http(&mut self.http_log, out.records);
                rows.extend(out.events);
                if out.close {
                    self.tcp.close(at, router, *id, segs);
                }
            }
        }
        self.http_conns
            .retain(|(id, conn)| self.tcp.is_open(*id) && !conn.is_closing());
    }

    /// Accepts new connections on port 443 and runs every open HTTPS connection on what its
    /// stream has brought.
    #[allow(clippy::too_many_arguments)]
    fn drive_https(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        http: &HttpTable,
        certs: &LeafCerts,
        segs: &mut Vec<tcp::SegmentOut>,
        rows: &mut Vec<Event>,
    ) {
        if http.has_tls_hosts() {
            while let Some(id) = self.tcp.accept(http::HTTPS_PORT) {
                if let Some(peer) = self.tcp.peer(id) {
                    let counter = self.https_accepted;
                    self.https_accepted += 1;
                    self.https_conns
                        .push((id, https::HttpsConn::new(peer.sta, at, counter)));
                }
            }
        }
        let ctx = TlsCtx {
            certs,
            default_host: http.tls_hostnames().next(),
        };
        for i in 0..self.https_conns.len() {
            let id = self.https_conns[i].0;
            let incoming = self.tcp.read(at, router, id, segs);
            if !incoming.is_empty() {
                let out = self.https_conns[i].1.feed(at, &ctx, http, &incoming);
                self.https_output(at, router, id, out, segs, rows);
            }
            let conn = &mut self.https_conns[i].1;
            if !conn.is_closing() && self.tcp.peer_closed(id) {
                let out = conn.on_eof();
                self.https_output(at, router, id, out, segs, rows);
            }
        }
        self.https_conns
            .retain(|(id, conn)| self.tcp.is_open(*id) && !conn.is_closing());
    }

    /// Writes an HTTPS connection's bytes to its stream, logs its exchanges and rows, and
    /// closes the stream when it is done.
    fn https_output(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        id: TcpId,
        out: https::HttpsOutput,
        segs: &mut Vec<tcp::SegmentOut>,
        rows: &mut Vec<Event>,
    ) {
        if !out.bytes.is_empty() {
            let _ = self.tcp.write(at, router, id, &out.bytes, segs);
        }
        log_http(&mut self.http_log, out.records);
        rows.extend(out.events);
        if out.close {
            self.tcp.close(at, router, id, segs);
        }
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn tcp_read(&mut self, at: Time, subnet: &Subnet, id: TcpId) -> (Vec<u8>, Outcome) {
        let mut segs = Vec::new();
        let bytes = self.tcp.read(at, subnet.router, id, &mut segs);
        (bytes, wrap_tcp_segments(subnet.router, segs))
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn tcp_write(
        &mut self,
        at: Time,
        subnet: &Subnet,
        id: TcpId,
        data: &[u8],
    ) -> (usize, Outcome) {
        let mut segs = Vec::new();
        let written = self.tcp.write(at, subnet.router, id, data, &mut segs);
        (written, wrap_tcp_segments(subnet.router, segs))
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn tcp_close(&mut self, at: Time, subnet: &Subnet, id: TcpId) -> Outcome {
        let mut segs = Vec::new();
        self.tcp.close(at, subnet.router, id, &mut segs);
        wrap_tcp_segments(subnet.router, segs)
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn tcp_abort(&mut self, subnet: &Subnet, id: TcpId) -> Outcome {
        let mut segs = Vec::new();
        self.tcp.abort(subnet.router, id, &mut segs);
        wrap_tcp_segments(subnet.router, segs)
    }
}

fn wrap_msdu(ethertype: u16, packet: &[u8]) -> Vec<u8> {
    let mut msdu = Vec::with_capacity(LLC_SNAP.len() + 2 + packet.len());
    msdu.extend(LLC_SNAP);
    msdu.extend(ethertype.to_be_bytes());
    msdu.extend(packet);
    msdu
}

fn wrap_tcp_segments(router: Ipv4Addr, segs: Vec<tcp::SegmentOut>) -> Outcome {
    let frames = segs
        .into_iter()
        .map(|seg| Outgoing {
            sta: seg.sta,
            msdu: wrap_msdu(IPV4, &datagram(router, seg.dst_ip, tcp::TCP, &seg.payload)),
        })
        .collect();
    Outcome {
        frames,
        rows: Vec::new(),
    }
}

/// The router's answer to the MSDU `msdu`, from its LLC header on, that station `sta` sent at
/// `at` to `da`, under `subnet`, its router at `router`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn answer(
    subnet: &Subnet,
    http: &HttpTable,
    certs: &LeafCerts,
    state: &mut SubnetState,
    router: Mac,
    at: Time,
    sta: Mac,
    da: Mac,
    msdu: &[u8],
) -> Outcome {
    if da != router && da != Mac::BROADCAST {
        return Outcome::default();
    }
    let Some((ethertype, body)) = msdu
        .strip_prefix(&LLC_SNAP)
        .and_then(|rest| rest.split_first_chunk::<2>())
    else {
        return Outcome::default();
    };
    match u16::from_be_bytes(*ethertype) {
        ARP => match arp(subnet, router, body) {
            Some(packet) => Outcome {
                frames: vec![Outgoing {
                    sta,
                    msdu: wrap_msdu(ARP, &packet),
                }],
                rows: Vec::new(),
            },
            None => Outcome {
                frames: Vec::new(),
                rows: unanswered_arp(body)
                    .map(|ip| Event::Unreachable { sta, ip })
                    .into_iter()
                    .collect(),
            },
        },
        IPV4 => ipv4(subnet, http, certs, state, at, sta, body),
        _ => Outcome::default(),
    }
}

/// An ARP Request for the router's address gets a Reply from the router. So does a probe for
/// it, whose sender address is 0.0.0.0 (RFC 5227 2.1.1), since the router defends its address
/// (RFC 5227 2.4): the Reply goes to the prober's hardware address with target address
/// 0.0.0.0. A probe for any other address and an announcement of the router's own address get
/// none, so a station keeps the address it probes.
fn arp(subnet: &Subnet, router: Mac, packet: &[u8]) -> Option<Vec<u8>> {
    // Ethernet and IPv4 addresses, and the Request opcode.
    let head = packet.get(..8)?;
    let sha = packet.get(8..14)?;
    let spa = ipv4_at(packet, 14)?;
    let tpa = ipv4_at(packet, 24)?;
    if head != [0, 1, 8, 0, 6, 4, 0, 1] || tpa != subnet.router || spa == subnet.router {
        return None;
    }
    let mut reply = vec![0, 1, 8, 0, 6, 4, 0, 2];
    reply.extend(router.0);
    reply.extend(subnet.router.octets());
    reply.extend(sha);
    reply.extend(spa.octets());
    Some(reply)
}

/// The address an ARP Request from a station asks for, when it is not the router's: an address
/// no host on the network answers, since the router is the only one. A probe, from 0.0.0.0, and
/// an announcement, whose sender and target addresses match, ask for none (RFC 5227 2.1.1 and
/// 2.3).
fn unanswered_arp(packet: &[u8]) -> Option<Ipv4Addr> {
    let head = packet.get(..8)?;
    let spa = ipv4_at(packet, 14)?;
    let tpa = ipv4_at(packet, 24)?;
    let asks = head == [0, 1, 8, 0, 6, 4, 0, 1] && !spa.is_unspecified() && spa != tpa;
    asks.then_some(tpa)
}

/// An IPv4 datagram of one fragment, with a good header checksum (RFC 791).
struct Datagram<'a> {
    src: Ipv4Addr,
    dst: Ipv4Addr,
    protocol: u8,
    payload: &'a [u8],
}

impl Datagram<'_> {
    fn parse(packet: &[u8]) -> Option<Datagram<'_>> {
        let first = *packet.first()?;
        let ihl = usize::from(first & 0xf) * 4;
        let total = usize::from(u16_at(packet, 2)?);
        let fragment = u16_at(packet, 6)? & 0x3fff;
        if first >> 4 != 4 || ihl < 20 || total < ihl || total > packet.len() || fragment != 0 {
            return None;
        }
        if checksum(&[&packet[..ihl]]) != 0 {
            return None;
        }
        Some(Datagram {
            src: ipv4_at(packet, 12)?,
            dst: ipv4_at(packet, 16)?,
            protocol: packet[9],
            payload: &packet[ihl..total],
        })
    }
}

/// An IPv4 datagram from the router: no options, Don't Fragment with Identification 0 (RFC
/// 6864 4.1), and a TTL of 64.
fn datagram(src: Ipv4Addr, dst: Ipv4Addr, protocol: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x45, 0];
    out.extend(((20 + payload.len()) as u16).to_be_bytes());
    out.extend([0, 0, 0x40, 0, 64, protocol, 0, 0]);
    out.extend(src.octets());
    out.extend(dst.octets());
    let sum = checksum(&[&out]);
    out[10..12].copy_from_slice(&sum.to_be_bytes());
    out.extend(payload);
    out
}

/// A datagram from the station to the router's address, or to a broadcast address for DHCP.
fn ipv4(
    subnet: &Subnet,
    http: &HttpTable,
    certs: &LeafCerts,
    state: &mut SubnetState,
    at: Time,
    sta: Mac,
    packet: &[u8],
) -> Outcome {
    let Some(ip) = Datagram::parse(packet) else {
        return Outcome::default();
    };
    let to_router = ip.dst == subnet.router;
    let broadcast = ip.dst == Ipv4Addr::BROADCAST || ip.dst == subnet.broadcast();
    match ip.protocol {
        ICMP if to_router => match echo(ip.payload) {
            Some(reply) => Outcome {
                frames: vec![Outgoing {
                    sta,
                    msdu: wrap_msdu(IPV4, &datagram(subnet.router, ip.src, ICMP, &reply)),
                }],
                rows: Vec::new(),
            },
            None => Outcome::default(),
        },
        tcp::TCP if to_router && !ip.src.is_unspecified() && !ip.src.is_broadcast() => {
            let mut segs = Vec::new();
            let mut rows = Vec::new();
            state
                .tcp
                .receive(at, subnet.router, sta, ip.src, ip.payload, &mut segs);
            if http.has_plain_hosts() || !state.http_conns.is_empty() {
                state.drive_http(at, subnet.router, http, &mut segs, &mut rows);
            }
            if http.has_tls_hosts() || !state.https_conns.is_empty() {
                state.drive_https(at, subnet.router, http, certs, &mut segs, &mut rows);
            }
            if let Some(broker) = &mut state.mqtt {
                broker.poll(at, subnet.router, &mut state.tcp, &mut segs, &mut rows);
            }
            let mut outcome = wrap_tcp_segments(subnet.router, segs);
            outcome.rows = rows;
            outcome
        }
        UDP if to_router || broadcast => {
            let Some((sport, dport, data)) = udp(&ip) else {
                return Outcome::default();
            };
            let Some((dst, port, reply, event)) = (match dport {
                DHCP_SERVER if sport == DHCP_CLIENT => {
                    dhcp::answer(subnet, &mut state.leased, sta, data)
                        .map(|(dst, reply, event)| (dst, DHCP_CLIENT, reply, event))
                }
                DNS | NTP if to_router && !ip.src.is_unspecified() && !ip.src.is_broadcast() => {
                    let result = if dport == DNS {
                        dns::answer(subnet, sta, data)
                    } else {
                        sntp::answer(subnet.epoch, at, sta, data)
                    };
                    result.map(|(reply, event)| (ip.src, sport, reply, Some(event)))
                }
                _ => None,
            }) else {
                return Outcome::default();
            };
            let segment = udp_segment(subnet.router, dport, dst, port, &reply);
            Outcome {
                frames: vec![Outgoing {
                    sta,
                    msdu: wrap_msdu(IPV4, &datagram(subnet.router, dst, UDP, &segment)),
                }],
                rows: event.into_iter().collect(),
            }
        }
        // The router forwards nothing: a datagram for another address, on the subnet or past
        // it, goes nowhere. A multicast one has no listener to reach.
        _ if !to_router && !broadcast && !ip.dst.is_multicast() && !ip.src.is_unspecified() => {
            Outcome {
                frames: Vec::new(),
                rows: vec![Event::Unreachable { sta, ip: ip.dst }],
            }
        }
        _ => Outcome::default(),
    }
}

/// An ICMP Echo Request with a good checksum gets its Echo Reply, with the same identifier,
/// sequence number and data (RFC 792).
fn echo(message: &[u8]) -> Option<Vec<u8>> {
    if message.get(..2)? != [8, 0] || message.len() < 8 || checksum(&[message]) != 0 {
        return None;
    }
    let mut reply = message.to_vec();
    reply[0] = 0;
    reply[2..4].fill(0);
    let sum = checksum(&[&reply]);
    reply[2..4].copy_from_slice(&sum.to_be_bytes());
    Some(reply)
}

/// The ports and the data of a UDP datagram, whose checksum is 0 or good (RFC 768).
fn udp<'a>(ip: &Datagram<'a>) -> Option<(u16, u16, &'a [u8])> {
    let segment = ip.payload;
    let len = usize::from(u16_at(segment, 4)?);
    let sum = u16_at(segment, 6)?;
    if len < 8 || len > segment.len() {
        return None;
    }
    let segment = &segment[..len];
    if sum != 0 && checksum(&[&pseudo_header(ip.src, ip.dst, UDP, len), segment]) != 0 {
        return None;
    }
    Some((u16_at(segment, 0)?, u16_at(segment, 2)?, &segment[8..]))
}

fn udp_segment(src: Ipv4Addr, sport: u16, dst: Ipv4Addr, dport: u16, data: &[u8]) -> Vec<u8> {
    let len = 8 + data.len();
    let mut out = Vec::with_capacity(len);
    out.extend(sport.to_be_bytes());
    out.extend(dport.to_be_bytes());
    out.extend((len as u16).to_be_bytes());
    out.extend([0, 0]);
    out.extend(data);
    // A computed 0 goes as all ones, since 0 means no checksum.
    let sum = match checksum(&[&pseudo_header(src, dst, UDP, len), &out]) {
        0 => 0xffff,
        sum => sum,
    };
    out[6..8].copy_from_slice(&sum.to_be_bytes());
    out
}

/// The IPv4 pseudo-header a UDP or TCP checksum covers.
pub(super) fn pseudo_header(src: Ipv4Addr, dst: Ipv4Addr, protocol: u8, len: usize) -> [u8; 12] {
    let mut out = [0; 12];
    out[..4].copy_from_slice(&src.octets());
    out[4..8].copy_from_slice(&dst.octets());
    out[9] = protocol;
    out[10..].copy_from_slice(&(len as u16).to_be_bytes());
    out
}

/// The Internet checksum of the parts, taken in order as one run of octets (RFC 1071): the
/// one's complement of the one's complement sum of its 16-bit words. A run with its checksum
/// in place sums to 0.
pub(super) fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum: u32 = 0;
    let mut odd: Option<u8> = None;
    for &b in parts.iter().flat_map(|part| part.iter()) {
        match odd.take() {
            Some(high) => sum += u32::from(u16::from_be_bytes([high, b])),
            None => odd = Some(b),
        }
    }
    if let Some(high) = odd {
        sum += u32::from(high) << 8;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn ipv4_at(bytes: &[u8], at: usize) -> Option<Ipv4Addr> {
    Some(Ipv4Addr::from(
        <[u8; 4]>::try_from(bytes.get(at..at + 4)?).ok()?,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const STA: Mac = Mac([0x02, 0, 0, 0, 0, 1]);
    pub(crate) const ROUTER: Mac = Mac([0x02, 0, 0, 0, 0, 0xfe]);

    // RFC 1071 3: the words 0001 f203 f4f5 f6f7 sum to ddf2, so their checksum is 220d.
    #[test]
    fn the_checksum_is_rfc_1071_s() {
        let words = [0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7];
        assert_eq!(checksum(&[&words]), 0x220d);
        assert_eq!(checksum(&[&words[..3], &words[3..]]), 0x220d);
        let mut with = words.to_vec();
        with.extend([0x22, 0x0d]);
        assert_eq!(checksum(&[&with]), 0);
        // An odd octet is padded with a zero.
        assert_eq!(checksum(&[&[0x01]]), !0x0100);
    }

    #[test]
    fn the_default_subnet_is_valid_and_a_bad_one_is_not() {
        let subnet = Subnet::default();
        assert!(subnet.is_valid());
        assert_eq!(subnet.lease(99), Ipv4Addr::new(192, 168, 1, 199));
        assert_eq!(subnet.broadcast(), Ipv4Addr::new(192, 168, 1, 255));
        assert!(subnet.names.iter().any(|n| n == "2.europe.pool.ntp.org"));
        for bad in [
            Subnet {
                leases: 156,
                ..Subnet::default()
            },
            Subnet {
                first_lease: Ipv4Addr::new(192, 168, 1, 1),
                ..Subnet::default()
            },
            Subnet {
                mask: Ipv4Addr::new(255, 0, 255, 0),
                ..Subnet::default()
            },
            Subnet {
                leases: 0,
                ..Subnet::default()
            },
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
        }
    }

    /// An MSDU of `ethertype` and `packet`.
    pub(crate) fn msdu(ethertype: u16, packet: &[u8]) -> Vec<u8> {
        let mut out = LLC_SNAP.to_vec();
        out.extend(ethertype.to_be_bytes());
        out.extend(packet);
        out
    }

    pub(crate) fn udp_msdu(
        src: Ipv4Addr,
        sport: u16,
        dst: Ipv4Addr,
        dport: u16,
        data: &[u8],
    ) -> Vec<u8> {
        let segment = udp_segment(src, sport, dst, dport, data);
        msdu(IPV4, &datagram(src, dst, UDP, &segment))
    }

    pub(crate) struct Answer {
        pub(crate) msdu: Vec<u8>,
        pub(crate) event: Option<Event>,
    }

    /// The UDP data of an answer, after checking its headers and checksums.
    pub(crate) fn udp_data(answer: &Answer) -> Vec<u8> {
        let packet = answer.msdu.strip_prefix(&msdu(IPV4, &[])[..]).unwrap();
        let ip = Datagram::parse(packet).unwrap();
        assert_eq!(ip.protocol, UDP);
        udp(&ip).unwrap().2.to_vec()
    }

    pub(crate) fn ask(subnet: &Subnet, leased: &mut Vec<Mac>, msdu: &[u8]) -> Option<Answer> {
        let mut state = SubnetState {
            leased: std::mem::take(leased),
            ..SubnetState::default()
        };
        let http = HttpTable::new();
        let mut outcome = answer(
            subnet,
            &http,
            &LeafCerts::default(),
            &mut state,
            ROUTER,
            Time::ZERO,
            STA,
            ROUTER,
            msdu,
        );
        *leased = state.leased;
        let frame = outcome.frames.pop()?;
        assert!(outcome.frames.is_empty());
        let event = outcome.rows.pop();
        assert!(outcome.rows.is_empty());
        Some(Answer {
            msdu: frame.msdu,
            event,
        })
    }

    fn arp_request(spa: [u8; 4], tpa: [u8; 4]) -> Vec<u8> {
        let mut p = vec![0, 1, 8, 0, 6, 4, 0, 1];
        p.extend(STA.0);
        p.extend(spa);
        p.extend([0; 6]);
        p.extend(tpa);
        msdu(ARP, &p)
    }

    // RFC 826: the Reply swaps the sender and target, with the router's hardware address.
    // RFC 5227 2.1.1: a probe has sender address 0.0.0.0, and one for another address, such as
    // the station's own lease, gets no answer.
    #[test]
    fn arp_answers_for_the_router_only() {
        let subnet = Subnet::default();
        let reply = ask(
            &subnet,
            &mut vec![],
            &arp_request([192, 168, 1, 100], [192, 168, 1, 1]),
        )
        .unwrap();
        let mut want = vec![0, 1, 8, 0, 6, 4, 0, 2];
        want.extend(ROUTER.0);
        want.extend([192, 168, 1, 1]);
        want.extend(STA.0);
        want.extend([192, 168, 1, 100]);
        assert_eq!(reply.msdu, msdu(ARP, &want));
        for (spa, tpa) in [
            ([0, 0, 0, 0], [192, 168, 1, 100]),
            ([0, 0, 0, 0], [192, 168, 1, 7]),
            ([192, 168, 1, 100], [192, 168, 1, 100]),
            ([192, 168, 1, 100], [192, 168, 1, 7]),
            ([192, 168, 1, 1], [192, 168, 1, 1]),
        ] {
            assert!(ask(&subnet, &mut vec![], &arp_request(spa, tpa)).is_none());
        }
    }

    // RFC 5227 2.4: the router defends its own address, so a probe for it gets a Reply, which
    // goes to the prober's hardware address with target address 0.0.0.0, the probe's sender.
    #[test]
    fn a_probe_for_the_routers_address_gets_a_reply() {
        let subnet = Subnet::default();
        let reply = ask(
            &subnet,
            &mut vec![],
            &arp_request([0, 0, 0, 0], [192, 168, 1, 1]),
        )
        .unwrap();
        let mut want = vec![0, 1, 8, 0, 6, 4, 0, 2];
        want.extend(ROUTER.0);
        want.extend([192, 168, 1, 1]);
        want.extend(STA.0);
        want.extend([0, 0, 0, 0]);
        assert_eq!(reply.msdu, msdu(ARP, &want));
    }

    // The clock's last second must be one a row can write, 9999-12-31T23:59:59Z (RFC 3339 5.6
    // has a four-digit year), at the end of the longest run, 2^64 ps.
    #[test]
    fn the_epoch_is_bounded_by_the_longest_run() {
        let with = |epoch| Subnet {
            epoch,
            ..Subnet::default()
        };
        assert_eq!(MAX_EPOCH, 253_383_854_055);
        assert!(with(MAX_EPOCH).is_valid());
        assert!(!with(MAX_EPOCH + 1).is_valid());
        assert!(!with(u64::MAX).is_valid());
        let sta = Ipv4Addr::new(192, 168, 1, 100);
        let request = udp_msdu(
            sta,
            123,
            Ipv4Addr::new(192, 168, 1, 1),
            NTP,
            &sntp::tests::request(),
        );
        let late = Time::from_ps(u64::MAX);
        let subnet = with(MAX_EPOCH);
        let http = HttpTable::new();
        let mut state = SubnetState::default();
        let outcome = answer(
            &subnet,
            &http,
            &LeafCerts::default(),
            &mut state,
            ROUTER,
            late,
            STA,
            ROUTER,
            &request,
        );
        let row = crate::Row {
            at: late,
            event: outcome.rows.into_iter().next().unwrap(),
        };
        assert!(
            row.json().contains(r#""sent":"9999-12-31T23:59:59."#),
            "{}",
            row.json()
        );
    }

    #[test]
    fn a_ping_to_the_router_gets_its_echo() {
        let subnet = Subnet::default();
        let sta = Ipv4Addr::new(192, 168, 1, 100);
        let mut request = vec![8, 0, 0, 0, 0x12, 0x34, 0, 1];
        request.extend(b"abcdefgh");
        let sum = checksum(&[&request]);
        request[2..4].copy_from_slice(&sum.to_be_bytes());
        let ping = msdu(IPV4, &datagram(sta, subnet.router, ICMP, &request));
        let reply = ask(&subnet, &mut vec![], &ping).unwrap();
        let ip = Datagram::parse(reply.msdu.strip_prefix(&msdu(IPV4, &[])[..]).unwrap()).unwrap();
        assert_eq!((ip.src, ip.dst, ip.protocol), (subnet.router, sta, ICMP));
        assert_eq!(checksum(&[ip.payload]), 0);
        assert_eq!(ip.payload[..2], [0, 0]);
        assert_eq!(ip.payload[4..], request[4..]);

        // A bad checksum, or a ping to another address, is dropped.
        let mut bad = request.clone();
        bad[9] ^= 1;
        assert!(
            ask(
                &subnet,
                &mut vec![],
                &msdu(IPV4, &datagram(sta, subnet.router, ICMP, &bad))
            )
            .is_none()
        );
        let other = Ipv4Addr::new(192, 168, 1, 7);
        assert!(
            ask(
                &subnet,
                &mut vec![],
                &msdu(IPV4, &datagram(sta, other, ICMP, &request))
            )
            .is_none()
        );
    }

    #[test]
    fn a_frame_to_another_address_or_a_fragment_is_dropped() {
        let subnet = Subnet::default();
        let sta = Ipv4Addr::new(192, 168, 1, 100);
        let query = dns::tests::query(7, "pool.ntp.org", 1);
        let good = udp_msdu(sta, 5000, subnet.router, DNS, &query);
        assert!(ask(&subnet, &mut vec![], &good).is_some());
        let other = Mac([0x02, 0, 0, 0, 0, 9]);
        let http = HttpTable::new();
        let mut state = SubnetState::default();
        assert!(
            answer(
                &subnet,
                &http,
                &LeafCerts::default(),
                &mut state,
                ROUTER,
                Time::ZERO,
                STA,
                other,
                &good
            )
            .frames
            .is_empty()
        );
        // More Fragments.
        let mut fragment = good.clone();
        fragment[8 + 6] = 0x20;
        fragment[8 + 10..8 + 12].fill(0);
        let sum = checksum(&[&fragment[8..8 + 20]]);
        fragment[8 + 10..8 + 12].copy_from_slice(&sum.to_be_bytes());
        assert!(ask(&subnet, &mut vec![], &fragment).is_none());
        // A bad UDP checksum.
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(ask(&subnet, &mut vec![], &bad).is_none());
        // No UDP checksum at all is fine.
        let mut none = good;
        none[8 + 20 + 6..8 + 20 + 8].fill(0);
        assert!(ask(&subnet, &mut vec![], &none).is_some());
    }

    /// A seeded xorshift.
    pub(crate) struct Rng(pub(crate) u64);

    impl Rng {
        pub(crate) fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        pub(crate) fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    // Every cut of every request, and requests corrupted at random, without a panic.
    #[test]
    fn no_msdu_panics_the_router() {
        let subnet = Subnet::default();
        let sta = Ipv4Addr::new(192, 168, 1, 100);
        let mut ping = vec![8, 0, 0xf7, 0xfe, 0, 0, 0, 1];
        ping.extend([0; 4]);
        let mut requests = vec![
            arp_request([192, 168, 1, 100], [192, 168, 1, 1]),
            msdu(IPV4, &datagram(sta, subnet.router, ICMP, &ping)),
            udp_msdu(
                sta,
                5000,
                subnet.router,
                DNS,
                &dns::tests::query(7, "pool.ntp.org", 1),
            ),
            udp_msdu(sta, 123, subnet.router, NTP, &sntp::tests::request()),
        ];
        for kind in [1, 3] {
            let request = dhcp::tests::request(kind, Some(subnet.first_lease), Some(subnet.router));
            requests.push(udp_msdu(
                Ipv4Addr::UNSPECIFIED,
                68,
                Ipv4Addr::BROADCAST,
                67,
                &request,
            ));
        }
        // Add TCP SYN segments (for both open and closed ports) to the fuzz corpus.
        for (dport, flags) in [(7000u16, 0x02u8), (7001, 0x02), (7000, 0x18)] {
            let mut seg = vec![0; 24];
            seg[0..2].copy_from_slice(&40000u16.to_be_bytes());
            seg[2..4].copy_from_slice(&dport.to_be_bytes());
            seg[4..8].copy_from_slice(&1000u32.to_be_bytes());
            seg[12] = 6 << 4;
            seg[13] = flags;
            seg[14..16].copy_from_slice(&5760u16.to_be_bytes());
            seg[20..24].copy_from_slice(&[2, 4, 0x05, 0x9c]);
            let sum = checksum(&[
                &pseudo_header(sta, subnet.router, tcp::TCP, seg.len()),
                &seg,
            ]);
            seg[16..18].copy_from_slice(&sum.to_be_bytes());
            requests.push(msdu(IPV4, &datagram(sta, subnet.router, tcp::TCP, &seg)));
        }
        let http = HttpTable::new();
        let mut state = SubnetState::new(&[7000], false, false, None);
        for request in &requests {
            assert!(
                !answer(
                    &subnet,
                    &http,
                    &LeafCerts::default(),
                    &mut state,
                    ROUTER,
                    Time::ZERO,
                    STA,
                    ROUTER,
                    request
                )
                .frames
                .is_empty(),
                "{request:02x?}"
            );
            for len in 0..request.len() {
                let outcome = answer(
                    &subnet,
                    &http,
                    &LeafCerts::default(),
                    &mut state,
                    ROUTER,
                    Time::ZERO,
                    STA,
                    ROUTER,
                    &request[..len],
                );
                // `answer` needs the 6-byte LLC/SNAP header, the EtherType and a 20-byte IPv4
                // header before it can build a frame. ARP reads 28 bytes after those same 8
                // header bytes, so its shortest frame is longer. A prefix under 28 bytes
                // produces no frame.
                if len < 28 {
                    assert!(
                        outcome.frames.is_empty(),
                        "a {len}-byte prefix produced a frame"
                    );
                }
            }
        }
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        for _ in 0..50_000 {
            let mut msdu = requests[rng.below(requests.len() as u64) as usize].clone();
            for _ in 0..1 + rng.below(4) {
                let k = rng.below(msdu.len() as u64) as usize;
                msdu[k] ^= 1 << rng.below(8);
            }
            if rng.below(3) == 0 {
                msdu.truncate(rng.below(msdu.len() as u64 + 1) as usize);
            }
            let _ = answer(
                &subnet,
                &http,
                &LeafCerts::default(),
                &mut state,
                ROUTER,
                Time::ZERO,
                STA,
                ROUTER,
                &msdu,
            );
            // The same past the checksums, so the parsers see the corruption.
            if msdu.len() > 8 + 20 && msdu[6..8] == [8, 0] {
                let ihl = usize::from(msdu[8] & 0xf) * 4;
                if ihl >= 20 && msdu.len() >= 8 + ihl {
                    msdu[8 + 10..8 + 12].fill(0);
                    let sum = checksum(&[&msdu[8..8 + ihl]]);
                    msdu[8 + 10..8 + 12].copy_from_slice(&sum.to_be_bytes());
                    let proto = msdu[8 + 9];
                    if proto == UDP && msdu.len() >= 8 + ihl + 8 {
                        msdu[8 + ihl + 6..8 + ihl + 8].fill(0);
                    } else if proto == tcp::TCP
                        && let Some(total) = u16_at(&msdu[8..], 2).map(usize::from)
                        && total >= ihl + 20
                        && 8 + total <= msdu.len()
                    {
                        let src = ipv4_at(&msdu[8..], 12).unwrap();
                        let dst = ipv4_at(&msdu[8..], 16).unwrap();
                        msdu[8 + ihl + 16..8 + ihl + 18].fill(0);
                        let seg_len = total - ihl;
                        let sum = checksum(&[
                            &pseudo_header(src, dst, tcp::TCP, seg_len),
                            &msdu[8 + ihl..8 + total],
                        ]);
                        msdu[8 + ihl + 16..8 + ihl + 18].copy_from_slice(&sum.to_be_bytes());
                    }
                }
                let _ = answer(
                    &subnet,
                    &http,
                    &LeafCerts::default(),
                    &mut state,
                    ROUTER,
                    Time::ZERO,
                    STA,
                    ROUTER,
                    &msdu,
                );
            }
        }
    }
}
