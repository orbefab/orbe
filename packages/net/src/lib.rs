//! The closed-world network a radio chip's frames reach: one access point on the air.
//!
//! A [`Network`] is a station on the air, as a chip with a radio is. It speaks through the
//! same calls as `orbe_mcu::Mcu`'s radio: [`run_until`](Network::run_until),
//! [`tuned`](Network::tuned), [`take_aired`](Network::take_aired), [`hear`](Network::hear) and
//! [`acked`](Network::acked), with the types of [`orbe_model::air`]. Its access point beacons,
//! answers probes, authenticates with Open System, associates with an AID, deauthenticates,
//! declines ADDBA, holds frames for a station in power save, and goes down and up. Under
//! WPA2-PSK it runs the 4-way handshake as the authenticator, then takes the station's Data
//! frames under CCMP-128 with a replay check, and seals its own. It does neither WPA3-SAE nor
//! PMF, and refuses a station that asks for them with their status codes. Frames follow IEEE
//! 802.11-2020.
//!
//! Behind it is a [`Subnet`] with one router at the access point's BSSID, which answers ARP
//! for its address, leases addresses over DHCP, answers pings, and serves DNS for a fixed list
//! of names and SNTP from the network's clock. It answers each request at the time it lands.
//!
//! It is its state: [`Clone`] is a checkpoint. What a scene sets is a [`Config`] behind an
//! [`Arc`], which every copy shares, and the rest is small. Its inputs are times and frames,
//! so equal networks given equal calls stay equal, and a run split at any limit is the same
//! run. Its nonces and keys come from a fixed seed, so they too are the same on every run.
//! The engine builds one from a netlist's `network`.
//!
//! It sends a station its Data frames at the fastest rate both name, up to 54 Mb/s ERP-OFDM,
//! and its EAPOL-Key, management, group and Null frames at 1 Mb/s, its lowest basic rate, as
//! Linux mac80211 does. It sends DIFS after the medium goes idle, with no random backoff. A
//! frame no station acknowledges is not sent again, and makes a [`Event::Lost`] row. It holds
//! no group frames for a station in power save, and it is neither HT nor QoS. Its ERP element
//! always says no non-ERP station is present, so it does not protect its ERP-OFDM frames even
//! when a station that offers only DSSS or CCK rates has joined. It sends no group Data frame,
//! so an answer to a station's broadcast goes to that station alone, and it does not pass
//! frames between stations. When a station's association ends, the frames held for it and the
//! bufferable ones already queued for it are dropped, each making an [`Event::Dropped`] row, as
//! mac80211 flushes a removed station's queues.

mod ccmp;
mod element;
mod frame;
mod http;
mod row;
mod rsn;
mod subnet;
mod timing;
pub mod tls;

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::net::Ipv4Addr;
use std::sync::Arc;

use orbe_crypto::prf::prf;
use orbe_model::air::{Ack, AirFrame, Channel, Rate, Signal};
use orbe_model::{Stop, Time};

pub use http::{
    HTTP_PORT, HTTPS_PORT, HttpBody, HttpHost, HttpMethod, HttpRecord, HttpRoute, HttpScheme,
    HttpTable, KEEPALIVE_TIMEOUT_PS, MAX_BODY_BYTES, MAX_HEADER_BYTES, MAX_HEADERS,
    REQUEST_TIMEOUT_PS,
};
pub use row::{By, Event, MqttDisconnReason, Row};
pub use subnet::{
    HANDSHAKE_TIMEOUT_PS, MQTT_PORT, MqttClientInfo, MqttConfig, MqttPublishError, Subnet, TcpId,
    TcpPeer,
};
pub use tls::{AlertLevel, TlsAlert};

use frame::Header;
use rsn::Ptk;
use timing::{BASIC, DIFS};

/// Appends `name` to `names` if not already present (case-insensitive).
fn push_dns_name(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        names.push(name.to_string());
    }
}

/// `ps` picoseconds after `at`.
fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

/// A MAC address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mac(pub [u8; 6]);

impl Mac {
    pub const BROADCAST: Mac = Mac([0xff; 6]);

    /// Whether it names a group, by its Individual/Group bit.
    pub const fn is_group(self) -> bool {
        self.0[0] & 1 != 0
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

/// The stations that have joined the network, as the access point and its router hold them
/// after one of its rows. A station has joined while it is associated, has its keys under
/// WPA2-PSK, and holds the address the router acked it during that association, or, when it
/// took no lease in that association, the address it sent from. Each change to them comes with
/// a row, so those after the last row a run made are those at its end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joined {
    /// Whether the access point is up.
    pub up: bool,
    /// Each joined station and its address, in the order the access point took them.
    pub stations: Vec<(Mac, Ipv4Addr)>,
}

impl Joined {
    /// The address of station `sta`, while it has joined.
    pub fn ip(&self, sta: Mac) -> Option<Ipv4Addr> {
        (self.stations.iter()).find_map(|&(mac, ip)| (mac == sta).then_some(ip))
    }

    /// The joined among `stations`.
    fn of(stations: &[Station]) -> impl Iterator<Item = (Mac, Ipv4Addr)> + '_ {
        (stations.iter()).filter_map(|station| Some((station.mac, station.ip?)))
    }

    /// Whether it is what a network with `state` holds.
    fn holds(&self, state: &State) -> bool {
        self.up == (state.power == Power::Up)
            && Joined::of(&state.stations).eq(self.stations.iter().copied())
    }
}

/// What the access point asks of a station that associates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security<'a> {
    /// No RSNE: any station associates.
    Open,
    /// An RSNE with CCMP-128 and the PSK AKM. A station associates when its own RSNE asks for
    /// them, and gets its keys when it knows the passphrase: 8 to 63 ASCII characters from
    /// space to `~` (J.4.1).
    Wpa2Psk { passphrase: &'a str },
}

/// `send_msdu` was given a time before the network has already run to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PastEvent {
    pub at: Time,
    pub reached: Time,
}

/// The access point a scene sets. Every copy of a network shares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    ssid: Box<[u8]>,
    bssid: Mac,
    channel: Channel,
    /// Its keys under WPA2-PSK.
    psk: Option<Psk>,
    subnet: Subnet,
    /// Extra dynamic hostnames registered via builder methods so [`with_subnet`](Self::with_subnet)
    /// keeps them in `subnet.names` regardless of builder call order.
    dns_names: Vec<String>,
    /// TCP ports listening for passive opens when the network starts.
    tcp_ports: Vec<u16>,
    /// Declarative HTTP/HTTPS virtual hosts and routes.
    http: HttpTable,
    /// Cached X.509 v3 DER leaf certificates for TLS hosts, built once behind `Arc`.
    tls_certs: tls::LeafCerts,
    /// Built-in MQTT 3.1.1 broker configuration, when enabled.
    mqtt: Option<MqttConfig>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Psk {
    /// The PMK, from the passphrase and the SSID.
    pmk: [u8; 32],
    /// The RSNE's body.
    rsne: Box<[u8]>,
    gtk: Box<[u8]>,
    gtk_index: u8,
    /// The last PN sent under the GTK. It sends no group Data frame yet, so it stays put.
    gtk_pn: u64,
    /// Where the key counter starts (12.7.5). Its values are the ANonces and the Key IVs.
    counter: [u8; 32],
}

/// The seed of the key counter and the GTK, in place of the random number of 12.7.5.
const SEED: [u8; 32] = *b"orbe-net: the fixed network seed";

impl Config {
    /// An access point named `ssid`, 1 to 32 octets, at `bssid`, an individual address, on
    /// `channel`, with the default [`Subnet`]. `None` for any other SSID or BSSID, or a
    /// passphrase out of range.
    pub fn new(ssid: &[u8], bssid: Mac, channel: Channel, security: Security) -> Option<Config> {
        if !matches!(ssid.len(), 1..=32) || bssid.is_group() {
            return None;
        }
        let psk = match security {
            Security::Open => None,
            Security::Wpa2Psk { passphrase } => {
                let printable = passphrase.bytes().all(|b| (0x20..=0x7e).contains(&b));
                if !matches!(passphrase.len(), 8..=63) || !printable {
                    return None;
                }
                // The key counter starts at PRF-256(seed, "Init Counter", AA || Time), with a
                // Time of 0 (12.7.5). Its first value is the GNonce of the GTK, which is
                // PRF-128(GMK, "Group key expansion", AA || GNonce), with the seed as the GMK
                // (12.7.1.4).
                let mut counter = [0; 32];
                prf(
                    &SEED,
                    b"Init Counter",
                    &[&bssid.0[..], &[0; 8]].concat(),
                    &mut counter,
                );
                let mut gtk = [0; 16];
                prf(
                    &SEED,
                    b"Group key expansion",
                    &[&bssid.0[..], &counter].concat(),
                    &mut gtk,
                );
                rsn::increment(&mut counter);
                Some(Psk {
                    pmk: rsn::pmk(passphrase.as_bytes(), ssid),
                    rsne: element::RSN_PSK.into(),
                    gtk: gtk.into(),
                    gtk_index: 1,
                    gtk_pn: 0,
                    counter,
                })
            }
        };
        Some(Config {
            ssid: ssid.into(),
            bssid,
            channel,
            psk,
            subnet: Subnet::default(),
            dns_names: Vec::new(),
            tcp_ports: Vec::new(),
            http: HttpTable::new(),
            tls_certs: tls::LeafCerts::default(),
            mqtt: None,
        })
    }

    /// The access point with `subnet` behind it. `None` when the subnet's mask is not
    /// contiguous, its leases are not host addresses of its subnet apart from the router's, or
    /// its epoch is past [`Subnet::epoch`]'s bound.
    pub fn with_subnet(mut self, mut subnet: Subnet) -> Option<Config> {
        subnet.is_valid().then(|| {
            for name in &self.dns_names {
                push_dns_name(&mut subnet.names, name);
            }
            for host in self.http.hostnames() {
                push_dns_name(&mut subnet.names, host);
            }
            if let Some(host) = self.mqtt.as_ref().and_then(|m| m.host.as_deref())
                && !host.is_empty()
            {
                push_dns_name(&mut subnet.names, host);
            }
            self.subnet = subnet;
            self
        })
    }

    /// Adds a dynamic hostname that the subnet's DNS server answers with the router's IPv4 address.
    pub fn with_dns_name(mut self, name: impl Into<String>) -> Config {
        let lower = name.into().to_ascii_lowercase();
        if !lower.is_empty() {
            push_dns_name(&mut self.dns_names, &lower);
            push_dns_name(&mut self.subnet.names, &lower);
        }
        self
    }

    /// Registers a declarative HTTP/HTTPS virtual host and adds its hostname to the subnet's DNS
    /// names. Non-TLS hosts are served on TCP port 80. A TLS host is served on port 443 alone,
    /// behind the leaf certificate this builds for it, and a plain request for it on port 80
    /// gets a reset. `None` when that port is already a TCP or MQTT listener: the subnet
    /// registers HTTP before MQTT, so a shared port would let the HTTP acceptor answer an
    /// MQTT CONNECT. A second host of the same scheme shares the one listener.
    pub fn with_http_host(mut self, host: HttpHost) -> Option<Config> {
        let port = if host.is_tls() {
            http::HTTPS_PORT
        } else {
            http::HTTP_PORT
        };
        let opens = if host.is_tls() {
            !self.http.has_tls_hosts()
        } else {
            !self.http.has_plain_hosts()
        };
        if opens && self.listener_taken(port) {
            return None;
        }
        if !host.hostname().is_empty() {
            push_dns_name(&mut self.subnet.names, host.hostname());
        }
        if host.is_tls() {
            self.tls_certs.insert(host.hostname());
        }
        self.http.insert(host);
        Some(self)
    }

    /// The configured HTTP/HTTPS virtual-host route table.
    pub fn http_hosts(&self) -> &HttpTable {
        &self.http
    }

    /// Opens TCP `port` on the router for passive connections from t = 0. Port 0 is ignored.
    /// The same port twice is one listener. `None` when HTTP, HTTPS, or the MQTT broker
    /// already listens there.
    #[cfg(feature = "test-api")]
    pub fn with_tcp_port(mut self, port: u16) -> Option<Config> {
        if port == 0 || self.tcp_ports.binary_search(&port).is_ok() {
            return Some(self);
        }
        if self.listener_taken(port) {
            return None;
        }
        if let Err(pos) = self.tcp_ports.binary_search(&port) {
            self.tcp_ports.insert(pos, port);
        }
        Some(self)
    }

    /// Enables the built-in MQTT 3.1.1 broker from `t = 0`. If `mqtt.host` is set, that hostname
    /// is added to DNS resolving to the router address. Port 0 is ignored and leaves the broker
    /// off. `None` when that port is already an HTTP, HTTPS, or TCP listener. Replacing a broker
    /// that was already set keeps a single MQTT listener. The broker closes a connection whose
    /// unparsed bytes pass 256 KiB, and every session end or broker close emits
    /// [`Event::MqttDisconn`] with a [`MqttDisconnReason`].
    pub fn with_mqtt(mut self, mqtt: MqttConfig) -> Option<Config> {
        if mqtt.port == 0 {
            return Some(self);
        }
        if self.http_or_tcp(mqtt.port) {
            return None;
        }
        if let Some(host) = mqtt.host.as_deref()
            && !host.is_empty()
        {
            push_dns_name(&mut self.subnet.names, host);
        }
        self.mqtt = Some(mqtt);
        Some(self)
    }

    /// Whether plain HTTP, HTTPS, or a TCP listener already has `port`. A second host of a
    /// scheme that is already listening does not count: that scheme has one listener.
    fn http_or_tcp(&self, port: u16) -> bool {
        (port == http::HTTP_PORT && self.http.has_plain_hosts())
            || (port == http::HTTPS_PORT && self.http.has_tls_hosts())
            || self.tcp_ports.binary_search(&port).is_ok()
    }

    /// Whether `port` already belongs to HTTP, HTTPS, a TCP listener, or the MQTT broker.
    fn listener_taken(&self, port: u16) -> bool {
        self.http_or_tcp(port) || self.mqtt.as_ref().is_some_and(|mqtt| mqtt.port == port)
    }

    /// The built-in MQTT broker configuration, when enabled.
    pub fn mqtt_config(&self) -> Option<&MqttConfig> {
        self.mqtt.as_ref()
    }

    /// Pre-builds and caches X.509 v3 DER leaf certificates for `hosts` behind `Arc`, besides
    /// those of its TLS hosts, so cloning the [`Config`] or [`Network`] never rebuilds them.
    pub fn with_tls_hosts<'a>(mut self, hosts: impl IntoIterator<Item = &'a str>) -> Config {
        for host in hosts {
            self.tls_certs.insert(host);
        }
        self
    }

    /// The cached TLS leaf certificates for this network configuration.
    pub fn tls_certs(&self) -> &tls::LeafCerts {
        &self.tls_certs
    }

    /// The key counter starting at `counter`, whose first value is the first ANonce.
    #[cfg(feature = "replay")]
    pub fn with_counter(mut self, counter: [u8; 32]) -> Config {
        if let Some(psk) = &mut self.psk {
            psk.counter = counter;
        }
        self
    }

    /// The RSNE body `rsne`, whose group cipher a station must ask for, and the GTK `gtk` with
    /// Key ID `index`, last sent with PN `pn`. The access point still takes only CCMP-128 Data
    /// frames from a station, and sends no group Data frame.
    #[cfg(feature = "replay")]
    pub fn with_group(mut self, rsne: &[u8], gtk: &[u8], index: u8, pn: u64) -> Config {
        if let Some(psk) = &mut self.psk {
            psk.rsne = rsne.into();
            psk.gtk = gtk.into();
            psk.gtk_index = index;
            psk.gtk_pn = pn;
        }
        self
    }
}

/// The most stations it keeps, authenticated or associated. Their AIDs are 1 to this.
pub const MAX_STATIONS: usize = 8;
/// The most frames it queues to send.
const QUEUE: usize = 16;
/// The most frames it holds for one station in power save.
const HELD: usize = 8;

// Status codes (9.4.1.9, Table 9-50).
const SUCCESS: u16 = 0;
const UNSPECIFIED_FAILURE: u16 = 1;
/// What an access point answers an SAE Authentication with when it does not do WPA3-SAE.
const UNSUPPORTED_AUTH_ALGORITHM: u16 = 13;
const AUTH_OUT_OF_SEQUENCE: u16 = 14;
const AP_FULL: u16 = 17;
const REQUEST_DECLINED: u16 = 37;

// Reason codes (9.4.1.7, Table 9-49).
const LEAVING: u16 = 3;
const CLASS2_FROM_NONAUTH: u16 = 6;
const CLASS3_FROM_NONASSOC: u16 = 7;
const FOURWAY_HANDSHAKE_TIMEOUT: u16 = 15;
const IE_IN_4WAY_DIFFERS: u16 = 17;

/// The Open System Authentication Algorithm Number (9.4.1.1).
const OPEN_SYSTEM: u16 = 0;
/// The Block Ack category (9.4.1.11, Table 9-51) and its ADDBA actions (9.6.4.1).
const BLOCK_ACK: u8 = 3;
const ADDBA_REQUEST: u8 = 0;
const ADDBA_RESPONSE: u8 = 1;

/// The network: one access point, and where its run has reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    config: Arc<Config>,
    state: State,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    reached: Time,
    power: Power,
    /// The earliest its next frame may start: DIFS after the medium last went idle, which is
    /// after its own last frame and the ACK it waited for, or after a frame it heard and the
    /// ACK it answered.
    idle: Time,
    /// The next target beacon transmission time, a whole number of beacon intervals from 0,
    /// or `None` past the last one whose beacon fits in a [`Time`].
    tbtt: Option<Time>,
    /// The last sequence number it sent.
    sequence: u16,
    stations: Vec<Station>,
    queue: VecDeque<Pending>,
    /// The frame on the air now, and the station that acknowledges it.
    airing: Option<(AirFrame, Option<Mac>)>,
    /// The frame that ended at the last stop, until [`Network::take_aired`].
    aired: Option<AirFrame>,
    /// The key counter's next value (12.7.5).
    counter: [u8; 32],
    /// The end of its last individually addressed frame, and its station, until
    /// [`Network::acked`].
    awaiting: Option<(Time, Mac)>,
    /// Each row it made, with the stations joined once it made it.
    rows: Vec<(Row, Arc<Joined>)>,
    /// The stations joined as of its last row, which each later row shares until they change.
    joined: Arc<Joined>,
    /// Mutable subnet state: DHCP leases and server-side TCP connections.
    subnet: subnet::SubnetState,
    /// Each MSDU it took from a station, for a test that replays a capture.
    #[cfg(feature = "replay")]
    delivered: Vec<(Mac, Vec<u8>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    Up,
    /// Down, once the Deauthentication it sends every station has gone.
    Leaving,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Station {
    mac: Mac,
    /// Its AID once associated, or `None` while only authenticated.
    aid: Option<u16>,
    /// Whether it is in power save, from the Power Management bit of its last frame.
    dozing: bool,
    /// The frames the access point holds for it while it dozes, oldest first.
    held: VecDeque<Arc<[u8]>>,
    /// Its RSNA under WPA2-PSK, from its association.
    rsna: Option<Rsna>,
    /// The rate of the Data frames the access point sends it, from its association.
    rate: Rate,
    /// The address the router acked it during its association, once it did, or the one it
    /// sent from when it took no lease in that association.
    ip: Option<Ipv4Addr>,
}

impl Station {
    /// Forgets its association. [`Network::flush`] drops its frames.
    fn unassociate(&mut self) {
        self.aid = None;
        self.dozing = false;
        self.rsna = None;
        self.rate = BASIC;
        self.ip = None;
    }
}

/// A station's 4-way handshake with the access point as the authenticator (12.7.6), then its
/// keys.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rsna {
    /// The body of the RSNE of its (Re)Association Request, which message 2 must repeat.
    rsne: Box<[u8]>,
    anonce: [u8; 32],
    /// The Key Replay Counter of the next EAPOL-Key frame to it.
    replay: u64,
    /// The Key Replay Counter of the first send of the message it is sending now. A reply may
    /// answer any of its sends.
    first: u64,
    /// How many times it has sent that message.
    sent: u8,
    /// When it sends it again, or gives up.
    deadline: Time,
    phase: Phase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    /// Sending message 1, waiting for message 2.
    Message1,
    /// Sending message 3 under the PTK message 2 gave, waiting for message 4.
    Message3(Ptk),
    /// Done: the TK, the last PN of each replay counter, and the last PN it sent.
    Keyed {
        tk: [u8; 16],
        pn: [u64; ccmp::COUNTERS],
        sent: u64,
    },
}

impl Rsna {
    fn timeout(&self) -> Option<Time> {
        match self.phase {
            Phase::Keyed { .. } => None,
            _ => Some(self.deadline),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pending {
    /// The earliest it may start.
    ready: Time,
    /// The station it goes to, or `None` for every station.
    to: Option<Mac>,
    out: Out,
    /// It answers a PS-Poll, so it goes while the station dozes, with More Data when the
    /// access point holds more.
    polled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Out {
    /// A Probe Response, built when it starts, since its Timestamp is then.
    Probe,
    Mpdu(Arc<[u8]>),
}

impl Network {
    pub fn new(config: Config) -> Network {
        let subnet = subnet::SubnetState::new(
            &config.tcp_ports,
            config.http.has_plain_hosts(),
            config.http.has_tls_hosts(),
            config.mqtt.as_ref(),
        );
        Network {
            state: State {
                reached: Time::ZERO,
                power: Power::Up,
                idle: Time::ZERO,
                tbtt: Some(Time::ZERO),
                sequence: 0xfff,
                stations: Vec::new(),
                queue: VecDeque::new(),
                airing: None,
                aired: None,
                counter: config.psk.as_ref().map_or([0; 32], |psk| psk.counter),
                awaiting: None,
                rows: Vec::new(),
                joined: Arc::new(Joined {
                    up: true,
                    stations: Vec::new(),
                }),
                subnet,
                #[cfg(feature = "replay")]
                delivered: Vec::new(),
            },
            config: Arc::new(config),
        }
    }

    /// Registers a declarative HTTP/HTTPS virtual host on this network, adding its hostname to
    /// DNS and opening TCP port 80 when the host is plain HTTP, or building its leaf certificate
    /// and opening port 443 when it is TLS. Returns whether the host was installed. `false`
    /// when this is the first host of that scheme and the port already belongs to HTTP, HTTPS,
    /// a TCP listener, or the MQTT broker: the network is unchanged, as with
    /// [`Config::with_http_host`]. A second host of the same scheme shares the one listener.
    #[cfg(feature = "test-api")]
    pub fn add_http_host(&mut self, host: HttpHost) -> bool {
        let tls = host.is_tls();
        let port = if tls {
            http::HTTPS_PORT
        } else {
            http::HTTP_PORT
        };
        let opens = if tls {
            !self.config.http.has_tls_hosts()
        } else {
            !self.config.http.has_plain_hosts()
        };
        // `tcp_listen` opens a port on the live stack without recording it on the config, so
        // the config check alone would let this host take that port.
        if opens && (self.config.listener_taken(port) || self.state.subnet.tcp.is_listening(port)) {
            return false;
        }
        let config = Arc::make_mut(&mut self.config);
        if !host.hostname().is_empty() {
            push_dns_name(&mut config.subnet.names, host.hostname());
        }
        if tls {
            config.tls_certs.insert(host.hostname());
        }
        config.http.insert(host);
        self.state.subnet.tcp.listen(port);
        true
    }

    /// Completed HTTP exchanges recorded by the router's HTTP responder, in chronological order.
    pub fn http_requests(&self) -> &[HttpRecord] {
        &self.state.subnet.http_log
    }

    /// The cached TLS leaf certificates shared by every clone of this network.
    pub fn tls_certs(&self) -> &tls::LeafCerts {
        self.config.tls_certs()
    }

    /// Runs from the last time it reached. Returns the first stop in `(reached, limit]`, where
    /// a frame it sent ends, with `record` set, or `None` once it has done everything up to
    /// `limit`. A run split at any limit is the same run.
    pub fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let limit = limit.max(self.state.reached);
        loop {
            if let Some((frame, _)) = &self.state.airing {
                let end = frame.end;
                if self.time_out(end.min(limit)) {
                    continue;
                }
                if end > limit {
                    break;
                }
                return Some(self.end_airing());
            }
            if !self.start_next(limit) {
                break;
            }
        }
        self.state.reached = limit;
        None
    }

    /// The channel it listens on: its own while the access point is up, `None` otherwise.
    pub fn tuned(&self) -> Option<Channel> {
        (self.state.power == Power::Up).then_some(self.config.channel)
    }

    /// Hands over the frame it put on the air that ended at the stop `run_until` last returned.
    pub fn take_aired(&mut self, mut aired: impl FnMut(AirFrame)) {
        if let Some(frame) = self.state.aired.take() {
            aired(frame);
        }
    }

    /// Another station's frame on its channel, which ended at `at`, where the network has run
    /// to. It returns whether the access point acknowledges it: every individually addressed
    /// Management or Data frame to its BSSID, and a PS-Poll. What it causes comes at least
    /// DIFS later.
    pub fn hear(&mut self, at: Time, frame: &AirFrame, _signal: Signal) -> Ack {
        if self.tuned() != Some(frame.channel) {
            return Ack::None;
        }
        let header = Header::parse(&frame.mpdu);
        let bssid = self.config.bssid;
        let acks = header.is_some_and(|h| {
            h.addr1 == bssid && (h.kind != frame::CONTROL || h.subtype == frame::PS_POLL)
        });
        let busy = if acks {
            timing::acked_after(frame.rate)
        } else {
            0
        };
        self.state.idle = self.state.idle.max(after(at, busy + DIFS));
        if let Some(h) = header
            && (h.addr1 == bssid || h.addr1 == Mac::BROADCAST)
            && !h.addr2.is_group()
        {
            self.receive(at, &h, &frame.mpdu);
        }
        if acks { Ack::Acked } else { Ack::None }
    }

    /// Whether the station acknowledged the frame it put on the air that ended at `at`.
    pub fn acked(&mut self, at: Time, ack: Ack) {
        if let Some((end, sta)) = self.state.awaiting.take()
            && end == at
            && ack == Ack::None
        {
            self.row(at, Event::Lost { sta });
        }
    }

    /// Takes the access point up or down at `at`, where the network has run to. Going down, it
    /// sends every station a Deauthentication, reason 3, and forgets them. Coming up, it
    /// beacons from the next target beacon time.
    pub fn set_up(&mut self, at: Time, up: bool) {
        let s = &mut self.state;
        match (up, s.power) {
            (false, Power::Up) => {
                let mut dropped = Vec::new();
                for station in &mut s.stations {
                    dropped.extend(std::iter::repeat_n(station.mac, station.held.len()));
                }
                for pending in s.queue.drain(..) {
                    dropped.push(pending.to.unwrap_or(Mac::BROADCAST));
                }
                let leaving = !s.stations.is_empty();
                s.stations.clear();
                s.power = if leaving { Power::Leaving } else { Power::Down };
                for sta in dropped {
                    self.row(at, Event::Dropped { sta });
                }
                self.row(at, Event::Down);
                if leaving {
                    self.send_deauth(at, Mac::BROADCAST, LEAVING, true);
                }
            }
            (true, Power::Leaving | Power::Down) => {
                s.power = Power::Up;
                s.tbtt = timing::next_tbtt(at);
                self.row(at, Event::Up);
            }
            _ => {}
        }
    }

    /// Hands over each row it made, in order.
    pub fn take_rows(&mut self, mut row: impl FnMut(Row)) {
        self.state.rows.drain(..).for_each(|(made, _)| row(made));
    }

    /// Hands over each row it made, in order, each with the stations joined once it made it.
    pub fn take_joined_rows(&mut self, mut row: impl FnMut(Row, Arc<Joined>)) {
        (self.state.rows.drain(..)).for_each(|(made, joined)| row(made, joined));
    }

    /// The stations joined now.
    pub fn joined(&self) -> Joined {
        Joined {
            up: self.state.power == Power::Up,
            stations: Joined::of(&self.state.stations).collect(),
        }
    }

    /// The time the network has run to.
    pub fn reached(&self) -> Time {
        self.state.reached
    }

    /// Queues `msdu` (from its LLC/SNAP header on) from the router to `sta` at `at`, sealed under
    /// CCMP-128 on a WPA2-PSK network. While `sta` dozes, the access point holds it and sets its
    /// bit in the next Beacon's TIM. Refuses a time before [`reached`](Self::reached).
    pub fn send_msdu(&mut self, at: Time, sta: Mac, msdu: &[u8]) -> Result<(), PastEvent> {
        self.check_time(at)?;
        self.send_data(at, sta, msdu, self.config.psk.is_some());
        Ok(())
    }

    /// Opens TCP `port` on the router for passive connections from the application. Port 0 is
    /// ignored. The same port twice is one listener. Returns `false` when an HTTP host, an
    /// HTTPS host, or the MQTT broker already listens there: the network is unchanged, as with
    /// [`Config::with_tcp_port`]. Returns `true` when the application is listening on `port`.
    #[cfg(feature = "test-api")]
    pub fn tcp_listen(&mut self, port: u16) -> bool {
        if port == 0 || self.state.subnet.tcp.is_app_port(port) {
            return true;
        }
        if self.state.subnet.tcp.is_listening(port) {
            return false;
        }
        self.state.subnet.tcp.listen_app(port);
        true
    }

    /// Stops listening for new TCP connections on a port the application opened with
    /// [`tcp_listen`](Self::tcp_listen) or [`Config::with_tcp_port`]. Existing connections stay
    /// open. A port held by an HTTP host, an HTTPS host, or the MQTT broker keeps listening.
    #[cfg(feature = "test-api")]
    pub fn tcp_unlisten(&mut self, port: u16) {
        if !self.state.subnet.tcp.unlisten_app(port) {
            return;
        }
        if self.config.tcp_ports.binary_search(&port).is_err() {
            return;
        }
        let config = Arc::make_mut(&mut self.config);
        if let Ok(pos) = config.tcp_ports.binary_search(&port) {
            config.tcp_ports.remove(pos);
        }
    }

    /// Returns the next accepted TCP connection on `port`, in acceptance order.
    #[cfg(feature = "test-api")]
    pub fn tcp_accept(&mut self, port: u16) -> Option<TcpId> {
        self.state.subnet.tcp.accept(port)
    }

    /// The peer endpoint and local port of an active TCP connection.
    #[cfg(feature = "test-api")]
    pub fn tcp_peer(&self, id: TcpId) -> Option<TcpPeer> {
        self.state.subnet.tcp.peer(id)
    }

    /// Number of in-order bytes buffered and ready to read on `id`.
    #[cfg(feature = "test-api")]
    pub fn tcp_readable(&self, id: TcpId) -> usize {
        self.state.subnet.tcp.readable(id)
    }

    /// Whether the peer has sent FIN (or the connection is no longer open).
    #[cfg(feature = "test-api")]
    pub fn tcp_peer_closed(&self, id: TcpId) -> bool {
        self.state.subnet.tcp.peer_closed(id)
    }

    /// Whether the connection is still active (not reset or fully closed).
    #[cfg(feature = "test-api")]
    pub fn tcp_is_open(&self, id: TcpId) -> bool {
        self.state.subnet.tcp.is_open(id)
    }

    /// Drains received in-order bytes from `id` at `at`, queuing a window update ACK if reading
    /// reopened a shrunk receive window. Refuses a time before [`reached`](Self::reached).
    #[cfg(feature = "test-api")]
    pub fn tcp_read(&mut self, at: Time, id: TcpId) -> Result<Vec<u8>, PastEvent> {
        self.check_time(at)?;
        let config = Arc::clone(&self.config);
        let (bytes, outcome) = self.state.subnet.tcp_read(at, &config.subnet, id);
        self.emit_outcome(at, outcome);
        Ok(bytes)
    }

    /// Queues `data` to send on `id` at `at` and emits ready segments up to the peer window cap.
    /// Returns the number of bytes accepted (0 if `id` is closed or unknown). Refuses a time
    /// before [`reached`](Self::reached).
    #[cfg(feature = "test-api")]
    pub fn tcp_write(&mut self, at: Time, id: TcpId, data: &[u8]) -> Result<usize, PastEvent> {
        self.check_time(at)?;
        let config = Arc::clone(&self.config);
        let (written, outcome) = self.state.subnet.tcp_write(at, &config.subnet, id, data);
        self.emit_outcome(at, outcome);
        Ok(written)
    }

    /// Closes the server's write half of `id` at `at`, sending FIN once all queued bytes go.
    /// Refuses a time before [`reached`](Self::reached).
    #[cfg(feature = "test-api")]
    pub fn tcp_close(&mut self, at: Time, id: TcpId) -> Result<(), PastEvent> {
        self.check_time(at)?;
        let config = Arc::clone(&self.config);
        let outcome = self.state.subnet.tcp_close(at, &config.subnet, id);
        self.emit_outcome(at, outcome);
        Ok(())
    }

    /// Aborts `id` immediately at `at` with RST+ACK and removes the connection. Refuses a time
    /// before [`reached`](Self::reached).
    #[cfg(feature = "test-api")]
    pub fn tcp_abort(&mut self, at: Time, id: TcpId) -> Result<(), PastEvent> {
        self.check_time(at)?;
        let config = Arc::clone(&self.config);
        let outcome = self.state.subnet.tcp_abort(&config.subnet, id);
        self.emit_outcome(at, outcome);
        Ok(())
    }

    /// Injects a broker-originated MQTT PUBLISH at `at`, updating topic state (and retained state
    /// when `retain` is true) and delivering QoS 0 PUBLISH packets to matching connected
    /// subscribers. A deadline still owed by `at` runs first, so its row is before this publish.
    /// A topic the broker would refuse, or a network with no broker, changes nothing, including
    /// how far the network has run.
    pub fn mqtt_publish(
        &mut self,
        at: Time,
        topic: &str,
        payload: &[u8],
        retain: bool,
    ) -> Result<(), MqttPublishError> {
        self.check_time(at).map_err(MqttPublishError::PastEvent)?;
        if self.state.subnet.mqtt.is_none() {
            return Err(MqttPublishError::NotEnabled);
        }
        if !subnet::mqtt::is_valid_topic_name(topic) {
            return Err(MqttPublishError::InvalidTopic);
        }
        // The caller lands a frame that ends by `at`. Running it here would take that stop.
        let stop = self.run_until(at);
        debug_assert!(
            stop.is_none(),
            "a publish runs only where the network has no frame ending"
        );
        let config = Arc::clone(&self.config);
        let outcome = self
            .state
            .subnet
            .mqtt_publish(at, &config.subnet, topic, payload, retain)?;
        self.emit_outcome(at, outcome);
        Ok(())
    }

    /// Current retained payload for `topic`, if the MQTT broker is enabled and holds one.
    pub fn mqtt_retained(&self, topic: &str) -> Option<&[u8]> {
        self.state.subnet.mqtt.as_ref()?.retained(topic)
    }

    /// Latest payload published on `topic` (retained or non-retained), if any.
    pub fn mqtt_topic(&self, topic: &str) -> Option<&[u8]> {
        self.state.subnet.mqtt.as_ref()?.topic(topic)
    }

    /// Map of the latest payload published on each MQTT topic, when the broker is enabled.
    pub fn mqtt_topics(&self) -> Option<&BTreeMap<String, Vec<u8>>> {
        self.state
            .subnet
            .mqtt
            .as_ref()
            .map(subnet::mqtt::Broker::topics)
    }

    /// Connected MQTT clients and their subscriptions, in deterministic connection order.
    pub fn mqtt_clients(&self) -> Vec<MqttClientInfo> {
        self.state
            .subnet
            .mqtt
            .as_ref()
            .map_or_else(Vec::new, subnet::mqtt::Broker::clients)
    }

    fn check_time(&self, at: Time) -> Result<(), PastEvent> {
        if at < self.state.reached {
            return Err(PastEvent {
                at,
                reached: self.state.reached,
            });
        }
        Ok(())
    }

    /// Hands over each MSDU it took from a station past the controlled port, from its LLC
    /// header on, in order.
    #[cfg(feature = "replay")]
    pub fn take_delivered(&mut self, mut delivered: impl FnMut(Mac, Vec<u8>)) {
        for (sta, msdu) in self.state.delivered.drain(..) {
            delivered(sta, msdu);
        }
    }

    fn row(&mut self, at: Time, event: Event) {
        let s = &mut self.state;
        if !s.joined.holds(s) {
            s.joined = Arc::new(Joined {
                up: s.power == Power::Up,
                stations: Joined::of(&s.stations).collect(),
            });
        }
        s.rows.push((Row { at, event }, Arc::clone(&s.joined)));
    }

    /// Ends the frame on the air at its end, which is a stop.
    fn end_airing(&mut self) -> Stop {
        let s = &mut self.state;
        let (frame, to) = s.airing.take().expect("a frame on the air");
        let end = frame.end;
        let acked = if to.is_some() {
            timing::acked_after(frame.rate)
        } else {
            0
        };
        s.reached = end;
        s.idle = s.idle.max(after(end, acked + DIFS));
        s.awaiting = to.map(|sta| (end, sta));
        s.aired = Some(frame);
        if s.power == Power::Leaving && s.queue.is_empty() {
            s.power = Power::Down;
        }
        Stop {
            at: end,
            sample: false,
            record: true,
        }
    }

    /// Puts its next frame on the air, if it starts by `limit`: a beacon at its target time,
    /// first on a tie, or the frame at the head of the queue. A frame to a station that dozes
    /// goes to that station's held frames instead. A handshake that times out by then goes
    /// first. Returns whether it did any of these.
    fn start_next(&mut self, limit: Time) -> bool {
        let s = &self.state;
        let beacon = (s.tbtt.filter(|_| s.power == Power::Up)).map(|tbtt| tbtt.max(s.idle));
        let queued = s.queue.front().map(|p| p.ready.max(s.idle));
        let start = match (beacon, queued) {
            (Some(b), Some(q)) if q < b => Some(q),
            (Some(b), _) => Some(b),
            (None, q) => q,
        };
        if self.time_out(start.map_or(limit, |start| start.min(limit))) {
            return true;
        }
        let Some(start) = start.filter(|&start| start <= limit) else {
            return false;
        };
        if beacon == Some(start) {
            let mpdu = self.beacon(start);
            // A beacon that would end past the end of time is not sent, and neither is any
            // after it.
            let fits = (start.as_ps()).checked_add(BASIC.airtime(mpdu.len() + 4));
            self.state.tbtt = fits.and_then(|_| timing::next_tbtt(start));
            if fits.is_some() {
                self.air(start, mpdu, None, BASIC);
            }
            return true;
        }
        let pending = self.state.queue.pop_front().expect("a queued frame");
        if let (Out::Mpdu(mpdu), Some(to), None) = (&pending.out, pending.to, pending.polled)
            && frame::bufferable(mpdu)
            && let Some(sta) = self.station(to)
            && sta.dozing
        {
            if sta.held.len() < HELD {
                sta.held.push_back(mpdu.clone());
            } else {
                self.row(start, Event::Dropped { sta: to });
            }
            return true;
        }
        let mut mpdu = match pending.out {
            Out::Probe => self.probe_response(start, pending.to.unwrap_or(Mac::BROADCAST)),
            Out::Mpdu(mpdu) => mpdu.to_vec(),
        };
        if pending.polled == Some(true) {
            mpdu[1] |= frame::MORE_DATA;
        }
        if let Some(to) = pending.to
            && frame::has_msdu(&mpdu)
            && !frame::carries_eapol(&mpdu)
            && self.station(to).is_none_or(|s| s.aid.is_none())
        {
            self.row(start, Event::Dropped { sta: to });
            return true;
        }
        let rate = match pending.to {
            Some(to) if frame::has_msdu(&mpdu) && !frame::carries_eapol(&mpdu) => {
                self.station(to).map_or(BASIC, |s| s.rate)
            }
            _ => BASIC,
        };
        if mpdu[0] >> 2 & 3 == frame::DATA && mpdu[1] & frame::PROTECTED != 0 {
            match self.seal(&mpdu) {
                Some(sealed) => mpdu = sealed,
                None => {
                    if let Some(sta) = pending.to {
                        self.row(start, Event::Dropped { sta });
                    }
                    return true;
                }
            }
        }
        self.air(start, mpdu, pending.to, rate);
        true
    }

    /// The Data frame `mpdu`, Protected set over its plaintext body, sealed under CCMP-128 with
    /// its station's TK and next PN, as it goes on the air, so its PNs rise in the order the
    /// station hears them. `None` when the station no longer holds keys, and the frame is
    /// dropped.
    fn seal(&mut self, mpdu: &[u8]) -> Option<Vec<u8>> {
        let sta = Mac(mpdu[4..10].try_into().expect("an address"));
        let Some(Rsna {
            phase: Phase::Keyed { tk, sent, .. },
            ..
        }) = &mut self.station(sta)?.rsna
        else {
            return None;
        };
        *sent += 1;
        Some(ccmp::seal(tk, 0, *sent, &mpdu[..24], &mpdu[24..]))
    }

    /// Puts `mpdu` on the air at `rate` from `start`, to `to` or to every station. An
    /// individually addressed frame's Duration reserves its ACK.
    fn air(&mut self, start: Time, mut mpdu: Vec<u8>, to: Option<Mac>, rate: Rate) {
        let s = &mut self.state;
        s.sequence = (s.sequence + 1) & 0xfff;
        frame::set_sequence(&mut mpdu, s.sequence);
        if to.is_some() {
            frame::set_duration(&mut mpdu, timing::duration_us(rate));
        }
        let frame = AirFrame {
            start,
            end: after(start, rate.airtime(mpdu.len() + 4)),
            channel: self.config.channel,
            rate,
            mpdu: mpdu.into(),
        };
        s.airing = Some((frame, to));
    }

    fn station(&mut self, mac: Mac) -> Option<&mut Station> {
        self.state.stations.iter_mut().find(|sta| sta.mac == mac)
    }

    /// Drops the frames of `sta`'s earlier association: those held for it, and the bufferable
    /// ones queued for it with `ready <= at`, recording [`Event::Dropped`] for each. Frames
    /// queued for a time after `at` have not arrived yet and stay in the queue. Linux mac80211
    /// likewise flushes a station's queues when it is removed.
    fn flush(&mut self, at: Time, sta: Mac) {
        let mut dropped = 0;
        if let Some(station) = self.station(sta) {
            dropped += station.held.len();
            station.held.clear();
        }
        self.state.queue.retain(|p| {
            let discard = p.to == Some(sta)
                && p.ready <= at
                && matches!(&p.out, Out::Mpdu(mpdu) if frame::bufferable(mpdu));
            if discard {
                dropped += 1;
            }
            !discard
        });
        for _ in 0..dropped {
            self.row(at, Event::Dropped { sta });
        }
    }

    /// Forgets `sta` and drops its frames.
    fn remove(&mut self, at: Time, sta: Mac) {
        self.flush(at, sta);
        self.state.stations.retain(|station| station.mac != sta);
    }

    /// Inserts `pending` at `pos` in the transmit queue. When the queue is full, the newest
    /// frame (at the back of the queue) is dropped and recorded with [`Event::Dropped`].
    fn insert_queued(&mut self, at: Time, pos: usize, pending: Pending) {
        let dropped = if pos < QUEUE {
            self.state.queue.insert(pos, pending);
            (self.state.queue.len() > QUEUE).then(|| self.state.queue.pop_back().expect("full"))
        } else {
            Some(pending)
        };
        if let Some(dropped) = dropped {
            self.row(
                at,
                Event::Dropped {
                    sta: dropped.to.unwrap_or(Mac::BROADCAST),
                },
            );
        }
    }

    fn queue(&mut self, at: Time, to: Mac, out: Out, polled: Option<bool>) {
        let pending = Pending {
            ready: at,
            to: (!to.is_group()).then_some(to),
            out,
            polled,
        };
        // Keep `ready` non-decreasing so a frame queued for a later time does not block
        // earlier answers behind it.
        let pos = self
            .state
            .queue
            .iter()
            .rposition(|p| p.ready <= at)
            .map_or(0, |i| i + 1);
        self.insert_queued(at, pos, pending);
    }

    fn send(&mut self, at: Time, subtype: u8, to: Mac, body: &[u8]) {
        let mut mpdu = frame::header(frame::MANAGEMENT, subtype, 0, to, self.config.bssid);
        mpdu.extend(body);
        self.queue(at, to, Out::Mpdu(mpdu.into()), None);
    }

    /// A Data frame from the DS to `sta`, of body `msdu` (9.3.2.1). With `protect`, it is sealed
    /// under CCMP-128 as it goes on the air.
    fn send_data(&mut self, at: Time, sta: Mac, msdu: &[u8], protect: bool) {
        let protected = if protect { frame::PROTECTED } else { 0 };
        let mut mpdu = frame::header(
            frame::DATA,
            0,
            frame::FROM_DS | protected,
            sta,
            self.config.bssid,
        );
        mpdu.extend(msdu);
        self.queue(at, sta, Out::Mpdu(mpdu.into()), None);
    }

    fn send_deauth(&mut self, at: Time, sta: Mac, reason: u16, deauth: bool) {
        let (subtype, event) = if deauth {
            (
                frame::DEAUTH,
                Event::Deauth {
                    sta,
                    reason,
                    by: By::Ap,
                },
            )
        } else {
            (
                frame::DISASSOC,
                Event::Disassoc {
                    sta,
                    reason,
                    by: By::Ap,
                },
            )
        };
        self.send(at, subtype, sta, &reason.to_le_bytes());
        self.row(at, event);
    }

    /// Timestamp, Beacon Interval and Capability Information, then the elements a Beacon
    /// (9.3.3.2, Table 9-27) and a Probe Response (9.3.3.10) share up to the TIM: SSID,
    /// Supported Rates and DSSS Parameter Set. The rates are the access point's whole set: 1,
    /// 2, 5.5 and 11 Mb/s basic, where its management and group frames go, and the ERP-OFDM
    /// rates its Data frames may take.
    fn bss_head(&self, start: Time, out: &mut Vec<u8>) {
        // The Timestamp is the TSF, microseconds from 0, when its first bit is on the air
        // (9.4.1.10): after the 192 us PLCP and the 24-octet header at the basic 1 Mb/s.
        let tsf = start.as_ps() / timing::US + 192 + 24 * 8;
        out.extend(tsf.to_le_bytes());
        out.extend(timing::BEACON_INTERVAL_TU.to_le_bytes());
        out.extend(self.capability().to_le_bytes());
        element::push(out, element::SSID, &self.config.ssid);
        element::push(out, element::SUPPORTED_RATES, &element::RATES);
        element::push(out, element::DSSS, &[self.config.channel.number()]);
    }

    /// The elements after the TIM: ERP, with no non-ERP station and no protection (9.4.2.11),
    /// Extended Supported Rates, and the RSNE under WPA2-PSK.
    fn bss_tail(&self, out: &mut Vec<u8>) {
        element::push(out, element::ERP, &[0]);
        element::push(out, element::EXTENDED_RATES, &element::EXTENDED);
        if let Some(psk) = &self.config.psk {
            element::push(out, element::RSN, &psk.rsne);
        }
    }

    /// Capability Information (9.4.1.4): ESS, Short Slot Time, and Privacy under WPA2-PSK.
    fn capability(&self) -> u16 {
        let privacy = if self.config.psk.is_some() { 1 << 4 } else { 0 };
        1 | privacy | 1 << 10
    }

    fn beacon(&self, start: Time) -> Vec<u8> {
        let mut mpdu = frame::header(
            frame::MANAGEMENT,
            frame::BEACON,
            0,
            Mac::BROADCAST,
            self.config.bssid,
        );
        self.bss_head(start, &mut mpdu);
        let beacons = start.as_ps() / timing::BEACON_INTERVAL;
        let period = u64::from(timing::DTIM_PERIOD);
        let count = ((period - beacons % period) % period) as u8;
        let mut aids: Vec<u16> = (self.state.stations.iter())
            .filter(|sta| !sta.held.is_empty())
            .filter_map(|sta| sta.aid)
            .collect();
        aids.sort_unstable();
        element::tim(&mut mpdu, count, timing::DTIM_PERIOD, aids.into_iter());
        self.bss_tail(&mut mpdu);
        mpdu
    }

    fn probe_response(&self, start: Time, to: Mac) -> Vec<u8> {
        let mut mpdu = frame::header(
            frame::MANAGEMENT,
            frame::PROBE_RESPONSE,
            0,
            to,
            self.config.bssid,
        );
        self.bss_head(start, &mut mpdu);
        self.bss_tail(&mut mpdu);
        mpdu
    }

    /// A frame to its BSSID, or a group frame, from station `h.addr2`.
    fn receive(&mut self, at: Time, h: &Header, mpdu: &[u8]) {
        let body = &mpdu[h.body..];
        let sta = h.addr2;
        let bssid = self.config.bssid;
        let to_us = h.addr1 == bssid;
        // The Power Management bit takes effect before the frame does, so a station that wakes
        // gets the frames held for it ahead of an answer to this one, as the MSDUs of one TID
        // go in order. A frame that starts or ends its membership is handled first, and its
        // bit after, so frames held for an association it ends are not sent.
        let power = (h.kind != frame::CONTROL && to_us).then_some(h.flags & frame::PWR_MGT != 0);
        let membership = h.kind == frame::MANAGEMENT
            && matches!(
                h.subtype,
                frame::AUTH
                    | frame::ASSOC_REQUEST
                    | frame::REASSOC_REQUEST
                    | frame::DISASSOC
                    | frame::DEAUTH
            );
        if let Some(dozing) = power
            && !membership
        {
            self.power_save(at, sta, dozing);
        }
        match (h.kind, h.subtype) {
            (frame::MANAGEMENT, frame::PROBE_REQUEST) => {
                if h.addr3.is_some_and(|a| a == bssid || a == Mac::BROADCAST) {
                    self.probe(at, sta, body);
                }
            }
            (frame::MANAGEMENT, _) if !to_us || h.addr3 != Some(bssid) => {}
            // The access point does not do PMF, so it drops a protected management frame.
            (frame::MANAGEMENT, _) if h.flags & frame::PROTECTED != 0 => {}
            (frame::MANAGEMENT, frame::AUTH) => self.authenticate(at, sta, body),
            (frame::MANAGEMENT, frame::ASSOC_REQUEST) => self.associate(at, sta, body, false),
            (frame::MANAGEMENT, frame::REASSOC_REQUEST) => self.associate(at, sta, body, true),
            (frame::MANAGEMENT, frame::DISASSOC) => {
                let reason = frame::u16_at(body, 0).unwrap_or(0);
                if let Some(station) = self.station(sta)
                    && station.aid.is_some()
                {
                    station.unassociate();
                    self.flush(at, sta);
                    self.row(
                        at,
                        Event::Disassoc {
                            sta,
                            reason,
                            by: By::Station,
                        },
                    );
                }
            }
            (frame::MANAGEMENT, frame::DEAUTH) => {
                let reason = frame::u16_at(body, 0).unwrap_or(0);
                if self.station(sta).is_some() {
                    self.remove(at, sta);
                    self.row(
                        at,
                        Event::Deauth {
                            sta,
                            reason,
                            by: By::Station,
                        },
                    );
                }
            }
            (frame::MANAGEMENT, frame::ACTION) if to_us && self.class3(at, sta) => {
                self.action(at, sta, body);
            }
            (frame::DATA, _)
                if to_us && h.flags & (frame::TO_DS | frame::FROM_DS) == frame::TO_DS =>
            {
                if self.class3(at, sta) && h.subtype & frame::NO_DATA == 0 {
                    self.data(at, h, mpdu);
                }
            }
            (frame::CONTROL, frame::PS_POLL) if to_us && self.class3(at, sta) => {
                self.poll(at, sta, h.duration & 0x3fff);
            }
            _ => {}
        }
        if let Some(dozing) = power
            && membership
        {
            self.power_save(at, sta, dozing);
        }
    }

    /// Answers a Probe Request whose SSID is the wildcard or its own (11.1.4.3).
    fn probe(&mut self, at: Time, sta: Mac, body: &[u8]) {
        let Some(ssid) = element::find(body, element::SSID) else {
            return;
        };
        if ssid.is_empty() || *ssid == *self.config.ssid {
            self.queue(at, sta, Out::Probe, None);
        }
    }

    /// Open System authentication (12.3.3.2): the station's frame 1 gets frame 2, with the
    /// status. Another algorithm is refused with status 13, and a frame out of sequence with
    /// 14. A station that authenticates again loses its association.
    fn authenticate(&mut self, at: Time, sta: Mac, body: &[u8]) {
        let (Some(algorithm), Some(sequence)) = (frame::u16_at(body, 0), frame::u16_at(body, 2))
        else {
            return;
        };
        let mut status = if algorithm != OPEN_SYSTEM {
            UNSUPPORTED_AUTH_ALGORITHM
        } else if sequence != 1 {
            AUTH_OUT_OF_SEQUENCE
        } else {
            SUCCESS
        };
        if status == SUCCESS {
            if let Some(station) = self.station(sta) {
                station.unassociate();
                self.flush(at, sta);
            } else if self.state.stations.len() < MAX_STATIONS {
                self.state.stations.push(Station {
                    mac: sta,
                    aid: None,
                    dozing: false,
                    held: VecDeque::new(),
                    rsna: None,
                    rate: BASIC,
                    ip: None,
                });
            } else {
                status = AP_FULL;
            }
        }
        let mut reply = Vec::with_capacity(6);
        reply.extend(algorithm.to_le_bytes());
        reply.extend(sequence.wrapping_add(1).to_le_bytes());
        reply.extend(status.to_le_bytes());
        self.send(at, frame::AUTH, sta, &reply);
        self.row(at, Event::Auth { sta, status });
    }

    /// An Association or Reassociation Request (9.3.3.5, 9.3.3.7) from an authenticated
    /// station (11.3.5.3). Its SSID must be the access point's, and under WPA2-PSK its RSNE
    /// must ask for CCMP-128 and PSK, and the 4-way handshake starts. The station keeps its
    /// AID, or takes the lowest free one, and its Data frames but EAPOL-Key ones go at the
    /// fastest rate both its rate elements and the access point's name. Frames held or already
    /// queued for an earlier association are dropped. A station that has not authenticated gets a
    /// Deauthentication, reason 6 (11.3.3).
    fn associate(&mut self, at: Time, sta: Mac, body: &[u8], reassoc: bool) {
        // Capability Information and Listen Interval, then the current AP's address in a
        // Reassociation Request.
        let Some(elements) = body.get(if reassoc { 10 } else { 4 }..) else {
            return;
        };
        if self.station(sta).is_none() {
            self.send_deauth(at, sta, CLASS2_FROM_NONAUTH, true);
            return;
        }
        // Its earlier association, if any, ends here, and the frames held or already queued for
        // it go.
        self.flush(at, sta);
        let ssid = element::find(elements, element::SSID);
        let rsne = element::find(elements, element::RSN);
        let status = if ssid != Some(&self.config.ssid) {
            UNSPECIFIED_FAILURE
        } else if let Some(psk) = &self.config.psk {
            match rsne {
                Some(rsne) => (element::check_rsne(rsne, &psk.rsne[2..6]).err()).unwrap_or(SUCCESS),
                None => element::INVALID_ELEMENT,
            }
        } else {
            SUCCESS
        };
        let used: Vec<u16> = self.state.stations.iter().filter_map(|s| s.aid).collect();
        let station = self.station(sta).expect("an authenticated station");
        let aid = if status == SUCCESS {
            let aid = station
                .aid
                .unwrap_or_else(|| (1..).find(|aid| !used.contains(aid)).expect("a free AID"));
            station.aid = Some(aid);
            station.rate = timing::data_rate(element::rates(elements));
            Some(aid)
        } else {
            station.aid = None;
            station.rate = BASIC;
            None
        };
        station.dozing = false;
        station.rsna = None;
        station.ip = None;
        // Capability Information, Status Code, and the AID with its two top bits set (9.4.1.8),
        // then the rates (9.3.3.6).
        let mut reply = Vec::with_capacity(24);
        reply.extend(self.capability().to_le_bytes());
        reply.extend(status.to_le_bytes());
        reply.extend(aid.map_or(0, |aid| aid | 0xc000).to_le_bytes());
        element::push(&mut reply, element::SUPPORTED_RATES, &element::RATES);
        element::push(&mut reply, element::EXTENDED_RATES, &element::EXTENDED);
        let subtype = if reassoc {
            frame::REASSOC_RESPONSE
        } else {
            frame::ASSOC_RESPONSE
        };
        self.send(at, subtype, sta, &reply);
        self.row(at, Event::Assoc { sta, status, aid });
        if let (Some(_), Some(rsne), Some(_)) = (&self.config.psk, rsne, aid) {
            let anonce = self.take_nonce();
            self.station(sta).expect("an associated station").rsna = Some(Rsna {
                rsne: rsne.into(),
                anonce,
                replay: 0,
                first: 0,
                sent: 0,
                deadline: at,
                phase: Phase::Message1,
            });
            self.send_key(at, sta);
        }
    }

    /// The key counter's next value, which it then moves on.
    fn take_nonce(&mut self) -> [u8; 32] {
        let nonce = self.state.counter;
        rsn::increment(&mut self.state.counter);
        nonce
    }

    /// Sends `sta` the message its handshake is at, and sets when that times out.
    fn send_key(&mut self, at: Time, sta: Mac) {
        let config = Arc::clone(&self.config);
        let Some(psk) = &config.psk else {
            return;
        };
        // The Key IV of message 3 is the low 16 octets of the key counter (12.7.2).
        let message_3 = matches!(
            self.station(sta).and_then(|station| station.rsna.as_ref()),
            Some(Rsna {
                phase: Phase::Message3(_),
                ..
            })
        );
        let iv = if message_3 {
            self.take_nonce()[16..].try_into().expect("16 octets")
        } else {
            [0; 16]
        };
        let Some(rsna) = self.station(sta).and_then(|station| station.rsna.as_mut()) else {
            return;
        };
        let replay = rsna.replay;
        rsna.replay += 1;
        if rsna.sent == 0 {
            rsna.first = replay;
        }
        rsna.sent += 1;
        let wait = if rsna.sent == 1 {
            timing::EAPOL_FIRST
        } else {
            timing::EAPOL_NEXT
        };
        rsna.deadline = after(at, wait);
        let msdu = match &rsna.phase {
            Phase::Message1 => rsn::message_1(
                replay,
                &rsna.anonce,
                &rsn::pmkid(&psk.pmk, config.bssid, sta),
            ),
            Phase::Message3(ptk) => {
                let group = rsn::Group {
                    rsne: &psk.rsne,
                    gtk: &psk.gtk,
                    index: psk.gtk_index,
                    pn: psk.gtk_pn,
                };
                rsn::message_3(ptk, replay, &rsna.anonce, iv, &group)
            }
            Phase::Keyed { .. } => return,
        };
        self.send_data(at, sta, &msdu, false);
    }

    /// Fires the earliest pending handshake or subnet deadline at or before `until`. Returns
    /// whether one fired.
    fn time_out(&mut self, until: Time) -> bool {
        let rsna = (self.state.stations.iter())
            .filter_map(|station| Some((station.rsna.as_ref()?.timeout()?, station.mac)))
            .min_by_key(|&(at, _)| at)
            .filter(|&(at, _)| at <= until);
        let subnet = self.state.subnet.next_deadline().filter(|&at| at <= until);
        match (rsna, subnet) {
            (Some((r_at, _)), Some(s_at)) if s_at < r_at => {
                let config = Arc::clone(&self.config);
                let outcome = self.state.subnet.on_timeout(s_at, &config.subnet);
                self.emit_outcome(s_at, outcome);
                true
            }
            (Some((at, sta)), _) => {
                let sent = self
                    .station(sta)
                    .and_then(|s| s.rsna.as_ref())
                    .map(|r| r.sent);
                if sent >= Some(timing::EAPOL_SENDS) {
                    self.remove(at, sta);
                    self.send_deauth(at, sta, FOURWAY_HANDSHAKE_TIMEOUT, true);
                } else {
                    self.send_key(at, sta);
                }
                true
            }
            (None, Some(at)) => {
                let config = Arc::clone(&self.config);
                let outcome = self.state.subnet.on_timeout(at, &config.subnet);
                self.emit_outcome(at, outcome);
                true
            }
            (None, None) => false,
        }
    }

    /// An EAPOL frame from an associated station (12.7.6). Message 2 must answer a send of
    /// message 1, carry a MIC under the PTK its SNonce gives, and repeat the station's RSNE, or
    /// the station is deauthenticated with reason 17. Message 4 must answer a send of message
    /// 3 and carry a MIC. Any other frame, or one whose MIC fails, is dropped, so a station with
    /// the wrong passphrase times out.
    fn eapol(&mut self, at: Time, sta: Mac, eapol: &[u8]) {
        let config = Arc::clone(&self.config);
        let (Some(psk), Some(key)) = (&config.psk, rsn::Key::parse(eapol)) else {
            return;
        };
        let Some(rsna) = self.station(sta).and_then(|station| station.rsna.as_mut()) else {
            return;
        };
        if !(rsna.first..rsna.replay).contains(&key.replay) {
            return;
        }
        match &rsna.phase {
            Phase::Message1 if key.info == rsn::MESSAGE_2 => {
                let ptk = Ptk::derive(&psk.pmk, config.bssid, sta, &rsna.anonce, key.nonce);
                if !key.mic_ok(&ptk.kck) {
                    return;
                }
                if element::find(key.data, element::RSN) != Some(&rsna.rsne) {
                    self.remove(at, sta);
                    self.send_deauth(at, sta, IE_IN_4WAY_DIFFERS, true);
                    return;
                }
                rsna.phase = Phase::Message3(ptk);
                rsna.sent = 0;
                self.send_key(at, sta);
            }
            Phase::Message3(ptk) if key.info == rsn::MESSAGE_4 => {
                if !key.mic_ok(&ptk.kck) {
                    return;
                }
                let tk = ptk.tk;
                rsna.phase = Phase::Keyed {
                    tk,
                    pn: [0; ccmp::COUNTERS],
                    sent: 0,
                };
                self.row(at, Event::Handshake { sta });
            }
            _ => {}
        }
    }

    /// A Data frame with a body from an associated station. Under WPA2-PSK, a protected frame
    /// is opened with the station's TK and dropped unless its PN is past the last of its replay
    /// counter (12.5.3.4.4). EAPOL goes to the handshake. The rest passes the controlled port
    /// when the network is open and the frame is not protected, or the network is WPA2-PSK and
    /// it is.
    fn data(&mut self, at: Time, h: &Header, mpdu: &[u8]) {
        let sta = h.addr2;
        let protected = h.flags & frame::PROTECTED != 0;
        let Some(station) = self.station(sta) else {
            return;
        };
        let msdu = if protected {
            let Some(Rsna {
                phase: Phase::Keyed { tk, pn, .. },
                ..
            }) = &mut station.rsna
            else {
                return;
            };
            let Some(opened) = ccmp::open(tk, 0, mpdu, h.body) else {
                return;
            };
            if opened.pn <= pn[opened.counter] {
                return;
            }
            pn[opened.counter] = opened.pn;
            opened.plaintext
        } else {
            mpdu[h.body..].to_vec()
        };
        let eapol =
            (msdu.strip_prefix(&rsn::LLC_SNAP)).and_then(|rest| rest.strip_prefix(&rsn::EAPOL));
        if let Some(eapol) = eapol {
            if !protected {
                self.eapol(at, sta, eapol);
            }
        } else if protected == self.config.psk.is_some()
            && let Some(da) = h.addr3
        {
            self.deliver(at, sta, da, msdu);
        }
    }

    /// An MSDU from an associated station to `da` past the controlled port, which goes to the
    /// subnet. The router's answers go back at once, under CCMP-128 on a WPA2-PSK network.
    fn deliver(&mut self, at: Time, sta: Mac, da: Mac, msdu: Vec<u8>) {
        let config = Arc::clone(&self.config);
        // A station that sends from an address of the subnet and took no lease in this
        // association holds it as one its firmware set, as `WiFi.config` does, and it has
        // joined with it. A lease from an earlier association does not count, since the
        // station may come back with a static address.
        if let Some(ip) = subnet::sender_address(&config.subnet, &msdu)
            && let Some(station) = self.station(sta)
            && station.aid.is_some()
            && station.ip.is_none()
        {
            station.ip = Some(ip);
            self.row(at, Event::StaticIp { sta, ip });
        }
        let outcome = subnet::answer(
            &config.subnet,
            &config.http,
            &config.tls_certs,
            &mut self.state.subnet,
            config.bssid,
            at,
            sta,
            da,
            &msdu,
        );
        #[cfg(feature = "replay")]
        self.state.delivered.push((sta, msdu));
        self.emit_outcome(at, outcome);
    }

    fn emit_outcome(&mut self, at: Time, outcome: subnet::Outcome) {
        let protect = self.config.psk.is_some();
        for frame in outcome.frames {
            self.send_data(at, frame.sta, &frame.msdu, protect);
        }
        for event in outcome.rows {
            if let Event::DhcpAck { sta, ip } = &event
                && let Some(station) = self.station(*sta)
                && station.aid.is_some()
            {
                station.ip = Some(*ip);
            }
            self.row(at, event);
        }
    }

    /// Whether `sta` is associated, so it may send a Class 3 frame. A station that is not gets
    /// a Disassociation, reason 7, when it has authenticated, and a Deauthentication otherwise
    /// (11.3.3).
    fn class3(&mut self, at: Time, sta: Mac) -> bool {
        match self.station(sta).map(|station| station.aid.is_some()) {
            Some(true) => true,
            Some(false) => {
                self.send_deauth(at, sta, CLASS3_FROM_NONASSOC, false);
                false
            }
            None => {
                self.send_deauth(at, sta, CLASS3_FROM_NONASSOC, true);
                false
            }
        }
    }

    /// Declines an ADDBA Request (9.6.4.2) with an ADDBA Response (9.6.4.3) of status 37 that
    /// echoes its Dialog Token, Block Ack Parameter Set and Block Ack Timeout. Other Action
    /// frames are dropped.
    fn action(&mut self, at: Time, sta: Mac, body: &[u8]) {
        let Some(&[BLOCK_ACK, ADDBA_REQUEST, token, p0, p1, t0, t1, ..]) = body.get(..9) else {
            return;
        };
        let mut reply = vec![BLOCK_ACK, ADDBA_RESPONSE, token];
        reply.extend(REQUEST_DECLINED.to_le_bytes());
        reply.extend([p0, p1, t0, t1]);
        self.send(at, frame::ACTION, sta, &reply);
        // The TID is bits 2 to 5 of the Block Ack Parameter Set (9.4.1.13).
        self.row(
            at,
            Event::AddbaDeclined {
                sta,
                tid: (p0 >> 2) & 0xf,
            },
        );
    }

    /// The Power Management bit of a frame from an associated station (11.2.3.2). Going into
    /// power save, the access point holds its bufferable frames. Leaving it, it sends them
    /// first.
    fn power_save(&mut self, at: Time, sta: Mac, dozing: bool) {
        let Some(station) = self.station(sta) else {
            return;
        };
        if station.aid.is_none() || station.dozing == dozing {
            return;
        }
        station.dozing = dozing;
        if dozing {
            self.row(at, Event::Doze { sta });
            return;
        }
        let held = std::mem::take(&mut station.held);
        self.row(at, Event::Wake { sta });
        // The held frames are older than any frame for it still queued, but for those that
        // answer a PS-Poll, which left the held ones first. So they go just ahead of the rest,
        // and its frames go in the order they were made.
        let queue = &self.state.queue;
        let by_ready = (queue.iter())
            .rposition(|p| p.ready <= at)
            .map_or(0, |i| i + 1);
        let start = (queue.iter())
            .position(|p| p.to == Some(sta) && p.polled.is_none())
            .map_or(by_ready, |i| i.min(by_ready));
        for (index, mpdu) in (start..).zip(held) {
            let pending = Pending {
                ready: at,
                to: Some(sta),
                out: Out::Mpdu(mpdu),
                polled: None,
            };
            self.insert_queued(at, index, pending);
        }
    }

    /// A PS-Poll (9.3.1.5) from an associated station in power save: the access point sends
    /// its oldest held frame, with More Data when it holds more, or a Null frame when it holds
    /// none (11.2.3.6).
    fn poll(&mut self, at: Time, sta: Mac, aid: u16) {
        let bssid = self.config.bssid;
        let Some(station) = self.station(sta) else {
            return;
        };
        if station.aid != Some(aid) {
            return;
        }
        let (mpdu, more) = match station.held.pop_front() {
            Some(mpdu) => (mpdu, !station.held.is_empty()),
            None => {
                let null = frame::header(frame::DATA, frame::NULL, frame::FROM_DS, sta, bssid);
                (null.into(), false)
            }
        };
        self.queue(at, sta, Out::Mpdu(mpdu), Some(more));
    }
}
