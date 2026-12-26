//! Deterministic server-side TCP (RFC 9293) for the subnet behind the access point.
//!
//! Passive open only: listens on configured ports, accepts connections with a deterministic ISN
//! counter and MSS 1436, caps in-flight data at `min(peer_wnd, 4 * peer_mss)` so bursts stay
//! inside the access point's power-save buffer, receives in order, retransmits on a deterministic
//! RTO timer, answers keepalive probes, handles FIN and RST teardown, and refuses closed ports
//! with RST+ACK.

use std::collections::VecDeque;
use std::net::Ipv4Addr;

use orbe_model::Time;

use super::{checksum, pseudo_header, u16_at};
use crate::{Mac, SEED};

/// IPv4 protocol number for TCP (RFC 9293).
pub(super) const TCP: u8 = 6;

/// Maximum segment size advertised on SYN+ACK, matching ESP32-S3 lwIP's `TCP_MSS`.
pub const MSS: u16 = 1436;
/// Default peer MSS when a SYN carries no MSS option (RFC 9293 3.7.1).
const DEFAULT_PEER_MSS: u16 = 536;
/// Receive buffer capacity and maximum advertised receive window.
pub const RX_WINDOW: usize = 8192;
/// Maximum in-flight segments per connection, keeping a burst inside the AP's 8-frame doze buffer.
pub const MAX_IN_FLIGHT_MSS: usize = 4;
/// Maximum concurrent TCP connections (including SYN-RECEIVED and TIME-WAIT).
pub const MAX_CONNECTIONS: usize = 16;

const MS: u64 = 1_000_000_000;
/// Initial retransmission timeout (500 ms).
pub const INITIAL_RTO_PS: u64 = 500 * MS;
/// Maximum retransmission timeout after exponential backoff (4 s).
///
/// Linux doubles this same timer and clamps it at `TCP_RTO_MAX` (120 s), including when a
/// retransmission is a zero-window probe. This stack clamps every retransmission and persist
/// probe at 4 s, so a peer that stops answering still aborts after six of those gaps. A 120 s
/// cap would move that abort.
pub const MAX_RTO_PS: u64 = 4_000 * MS;
/// Maximum consecutive retransmission timeouts before aborting a connection.
pub const MAX_RETRIES: u8 = 6;
/// Initial zero-window persist probe interval (500 ms).
pub const INITIAL_PERSIST_PS: u64 = 500 * MS;
/// Maximum zero-window persist probe interval after exponential backoff (4 s).
pub const MAX_PERSIST_PS: u64 = 4_000 * MS;
/// Maximum consecutive unanswered zero-window probes before aborting a connection.
pub const MAX_UNANSWERED_PROBES: u8 = 6;
/// Duration a closed connection stays in TIME-WAIT before its slot is reclaimed (4 s).
pub const TIME_WAIT_PS: u64 = 4_000 * MS;
/// Duration a locally closed connection stays in FIN-WAIT-2 waiting for the peer's FIN before its
/// slot is silently reclaimed (60 s), matching Linux's `TCP_FIN_TIMEOUT` (`tcp_fin_timeout`).
pub const FIN_WAIT_2_PS: u64 = 60_000 * MS;

// TCP header flags (RFC 9293 3.1).
const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PSH: u8 = 0x08;
const ACK: u8 = 0x10;

/// Identifier of one accepted TCP connection, allocated monotonically from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TcpId(u64);

/// The peer endpoint and local listening port of a TCP connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpPeer {
    pub sta: Mac,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub local_port: u16,
}

/// An outgoing TCP segment to wrap in IPv4 and deliver to `sta`.
pub(crate) struct SegmentOut {
    pub(crate) sta: Mac,
    pub(crate) dst_ip: Ipv4Addr,
    pub(crate) payload: Vec<u8>,
}

/// Parsed incoming TCP segment.
struct Segment<'a> {
    src_port: u16,
    dst_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u16,
    mss: Option<u16>,
    payload: &'a [u8],
}

impl<'a> Segment<'a> {
    fn parse(src_ip: Ipv4Addr, dst_ip: Ipv4Addr, bytes: &'a [u8]) -> Option<Segment<'a>> {
        if bytes.len() < 20 || bytes.len() > usize::from(u16::MAX) {
            return None;
        }
        let header_len = usize::from(bytes[12] >> 4) * 4;
        if header_len < 20 || header_len > bytes.len() {
            return None;
        }
        if checksum(&[&pseudo_header(src_ip, dst_ip, TCP, bytes.len()), bytes]) != 0 {
            return None;
        }
        let src_port = u16_at(bytes, 0)?;
        let dst_port = u16_at(bytes, 2)?;
        if src_port == 0 || dst_port == 0 {
            return None;
        }
        let seq = u32_at(bytes, 4)?;
        let ack = u32_at(bytes, 8)?;
        let flags = bytes[13];
        let window = u16_at(bytes, 14)?;
        let mss = parse_mss(&bytes[20..header_len]);
        Some(Segment {
            src_port,
            dst_port,
            seq,
            ack,
            flags,
            window,
            mss,
            payload: &bytes[header_len..],
        })
    }
}

/// Walks TCP header options and returns the MSS value if a valid MSS option is present.
fn parse_mss(options: &[u8]) -> Option<u16> {
    let mut i = 0;
    while i < options.len() {
        match options[i] {
            0 => break,
            1 => i += 1,
            kind => {
                let len = usize::from(*options.get(i + 1)?);
                if len < 2 || i + len > options.len() {
                    break;
                }
                if kind == 2 && len == 4 {
                    let mss = u16::from_be_bytes([options[i + 2], options[i + 3]]);
                    if mss > 0 {
                        return Some(mss);
                    }
                }
                i += len;
            }
        }
    }
    None
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[inline]
fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

#[inline]
fn seq_le(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) <= 0
}

#[inline]
fn seq_gt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

#[inline]
fn seq_ge(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

fn add_time(at: Time, delta_ps: u64) -> Option<Time> {
    at.as_ps().checked_add(delta_ps).map(Time::from_ps)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnState {
    SynReceived,
    Established,
    CloseWait,
    FinWait1,
    FinWait2,
    Closing,
    LastAck,
    TimeWait,
}

/// Active timer on a TCP connection.
///
/// Retransmission, zero-window persist, FIN-WAIT-2, and TIME-WAIT are mutually exclusive states,
/// each carrying only the state valid for that timer so persist probes and data retransmissions
/// cannot share deadlines or retry counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConnTimer {
    Idle,
    /// Retransmission timer for SYN+ACK, in-flight data, or FIN.
    ///
    /// `retries` counts unanswered firings. While the peer window is 0, a firing is a probe
    /// (RFC 9293 MUST-35): a valid ACK clears `retries` and leaves the deadline and `rto_ps`
    /// alone, so the interval keeps backing off up to [`MAX_RTO_PS`] instead of aborting after
    /// [`MAX_RETRIES`] (MUST-37, SHLD-17). A peer that stops answering still reaches
    /// [`MAX_RETRIES`] on this timer.
    Retransmit {
        deadline: Time,
        rto_ps: u64,
        retries: u8,
    },
    /// Zero-window persist timer when `peer_wnd == 0`, unsent data or a pending FIN is queued, and
    /// nothing is in flight.
    ///
    /// Backoff doubles from [`INITIAL_PERSIST_PS`] up to [`MAX_PERSIST_PS`]. `unanswered` counts
    /// consecutive probes with no ACK from the peer and resets to 0 on every ACK (RFC 9293
    /// MUST-37), so an acknowledging peer keeps the connection open indefinitely while a dead peer
    /// is aborted after [`MAX_UNANSWERED_PROBES`] unanswered probes.
    Persist {
        deadline: Time,
        backoff_ps: u64,
        unanswered: u8,
    },
    /// FIN-WAIT-2 timeout (`FIN_WAIT_2_PS`), dropping an orphaned half-closed slot silently.
    FinWait2 {
        deadline: Time,
    },
    /// TIME-WAIT 2*MSL timer.
    TimeWait {
        deadline: Time,
    },
}

impl ConnTimer {
    fn deadline(self) -> Option<Time> {
        match self {
            ConnTimer::Idle => None,
            ConnTimer::Retransmit { deadline, .. }
            | ConnTimer::Persist { deadline, .. }
            | ConnTimer::FinWait2 { deadline }
            | ConnTimer::TimeWait { deadline } => Some(deadline),
        }
    }

    fn arm_retransmit(at: Time) -> ConnTimer {
        match add_time(at, INITIAL_RTO_PS) {
            Some(deadline) => ConnTimer::Retransmit {
                deadline,
                rto_ps: INITIAL_RTO_PS,
                retries: 0,
            },
            None => ConnTimer::Idle,
        }
    }

    fn arm_persist(at: Time) -> ConnTimer {
        match add_time(at, INITIAL_PERSIST_PS) {
            Some(deadline) => ConnTimer::Persist {
                deadline,
                backoff_ps: INITIAL_PERSIST_PS,
                unanswered: 0,
            },
            None => ConnTimer::Idle,
        }
    }

    fn arm_fin_wait_2(at: Time) -> ConnTimer {
        match add_time(at, FIN_WAIT_2_PS) {
            Some(deadline) => ConnTimer::FinWait2 { deadline },
            None => ConnTimer::Idle,
        }
    }

    fn arm_time_wait(at: Time) -> ConnTimer {
        match add_time(at, TIME_WAIT_PS) {
            Some(deadline) => ConnTimer::TimeWait { deadline },
            None => ConnTimer::Idle,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Connection {
    id: TcpId,
    sta: Mac,
    peer_ip: Ipv4Addr,
    peer_port: u16,
    local_port: u16,
    state: ConnState,

    // Receive side (peer -> server).
    rcv_nxt: u32,
    rx: VecDeque<u8>,
    peer_fin: bool,
    advertised_wnd: u16,

    // Send side (server -> peer).
    snd_una: u32,
    snd_nxt: u32,
    /// Sequence and ACK numbers of the last window update (RFC 9293 3.10.7.4).
    snd_wl1: u32,
    snd_wl2: u32,
    peer_wnd: u16,
    peer_mss: u16,
    /// Unacknowledged bytes starting at `snd_una` followed by unsent queued bytes.
    tx: VecDeque<u8>,
    /// True while our SYN is unacked (consumes 1 sequence number at `snd_una`).
    syn_unacked: bool,
    /// Listener requested a graceful close and our FIN has not been sent yet.
    close_requested: bool,
    /// Our FIN is currently in flight (consumes 1 sequence number after all `tx` bytes).
    fin_sent: bool,
    /// Pending ACK to emit if no data/FIN segment carries it on flush.
    ack_needed: bool,

    /// Mutually exclusive retransmission, persist, FIN-WAIT-2, or TIME-WAIT timer.
    timer: ConnTimer,
}

/// Parameters of an outgoing TCP segment on a connection.
struct OutSeg<'a> {
    seq: u32,
    ack: u32,
    flags: u8,
    mss: Option<u16>,
    payload: &'a [u8],
}

impl Connection {
    fn peer(&self) -> TcpPeer {
        TcpPeer {
            sta: self.sta,
            ip: self.peer_ip,
            port: self.peer_port,
            local_port: self.local_port,
        }
    }

    fn rcv_wnd(&self) -> u16 {
        RX_WINDOW
            .saturating_sub(self.rx.len())
            .min(usize::from(u16::MAX)) as u16
    }

    /// Data bytes currently sent and unacknowledged (excluding SYN and FIN).
    fn sent_data_bytes(&self) -> usize {
        debug_assert!(!self.syn_unacked);
        let in_flight = self.snd_nxt.wrapping_sub(self.snd_una) as usize;
        in_flight.saturating_sub(usize::from(self.fin_sent))
    }

    fn emit_segment(&mut self, router: Ipv4Addr, seg: OutSeg<'_>, out: &mut Vec<SegmentOut>) {
        let wnd = self.rcv_wnd();
        self.advertised_wnd = wnd;
        let bytes = build_segment(
            router,
            self.local_port,
            self.peer_ip,
            self.peer_port,
            wnd,
            seg,
        );
        out.push(SegmentOut {
            sta: self.sta,
            dst_ip: self.peer_ip,
            payload: bytes,
        });
    }

    fn emit_syn_ack(&mut self, router: Ipv4Addr, out: &mut Vec<SegmentOut>) {
        self.emit_segment(
            router,
            OutSeg {
                seq: self.snd_una,
                ack: self.rcv_nxt,
                flags: SYN | ACK,
                mss: Some(MSS),
                payload: &[],
            },
            out,
        );
    }

    /// RFC 9293 3.10.7.4. Take `SEG.WND` when `SND.WL1 < SEG.SEQ`, or when `SND.WL1 = SEG.SEQ`
    /// and `SND.WL2 <= SEG.ACK`. A duplicate ACK is the second case, so it may shrink the
    /// window, including down to zero. A zero window then probes instead of counting toward
    /// the retransmission abort.
    fn update_peer_window(&mut self, seg: &Segment<'_>) {
        if seq_lt(self.snd_wl1, seg.seq)
            || (self.snd_wl1 == seg.seq && seq_le(self.snd_wl2, seg.ack))
        {
            self.peer_wnd = seg.window;
            self.snd_wl1 = seg.seq;
            self.snd_wl2 = seg.ack;
        }
    }

    /// Emits ready TX data up to `min(peer_wnd, 4 * peer_mss)` in flight, a FIN if requested and
    /// it fits in the send window after all data has been sent, or a bare ACK if `ack_needed`.
    fn flush(&mut self, at: Time, router: Ipv4Addr, out: &mut Vec<SegmentOut>) {
        if matches!(self.state, ConnState::SynReceived) {
            return;
        }
        if matches!(self.state, ConnState::TimeWait) {
            if self.ack_needed {
                self.ack_needed = false;
                self.emit_segment(
                    router,
                    OutSeg {
                        seq: self.snd_nxt,
                        ack: self.rcv_nxt,
                        flags: ACK,
                        mss: None,
                        payload: &[],
                    },
                    out,
                );
            }
            return;
        }

        let cap = usize::from(self.peer_wnd).min(MAX_IN_FLIGHT_MSS * usize::from(self.peer_mss));
        let mss = usize::from(self.peer_mss).max(1);
        let mut sent = self.sent_data_bytes();

        while sent < self.tx.len() {
            let in_flight = self.snd_nxt.wrapping_sub(self.snd_una) as usize;
            let avail = cap.saturating_sub(in_flight);
            if avail == 0 {
                break;
            }
            let chunk = (self.tx.len() - sent).min(avail).min(mss);
            let mut buf = Vec::with_capacity(chunk);
            for i in sent..sent + chunk {
                buf.push(self.tx[i]);
            }
            let seq = self.snd_nxt;
            sent += chunk;
            self.snd_nxt = self.snd_nxt.wrapping_add(chunk as u32);
            let mut flags = ACK;
            if sent == self.tx.len() {
                flags |= PSH;
                if self.close_requested && !self.fin_sent && chunk < avail {
                    flags |= FIN;
                    self.snd_nxt = self.snd_nxt.wrapping_add(1);
                    self.close_requested = false;
                    self.fin_sent = true;
                    self.transition_on_fin_sent();
                }
            }
            self.ack_needed = false;
            self.emit_segment(
                router,
                OutSeg {
                    seq,
                    ack: self.rcv_nxt,
                    flags,
                    mss: None,
                    payload: &buf,
                },
                out,
            );
            if !matches!(self.timer, ConnTimer::Retransmit { .. }) {
                self.timer = ConnTimer::arm_retransmit(at);
            }
        }

        if self.close_requested && !self.fin_sent && sent == self.tx.len() {
            let in_flight = self.snd_nxt.wrapping_sub(self.snd_una) as usize;
            if in_flight < cap {
                let seq = self.snd_nxt;
                self.snd_nxt = self.snd_nxt.wrapping_add(1);
                self.close_requested = false;
                self.fin_sent = true;
                self.transition_on_fin_sent();
                self.ack_needed = false;
                self.emit_segment(
                    router,
                    OutSeg {
                        seq,
                        ack: self.rcv_nxt,
                        flags: FIN | ACK,
                        mss: None,
                        payload: &[],
                    },
                    out,
                );
                if !matches!(self.timer, ConnTimer::Retransmit { .. }) {
                    self.timer = ConnTimer::arm_retransmit(at);
                }
            }
        }

        // If peer closed its receive window to 0 while we have unsent data or a pending FIN and
        // nothing in flight, arm the persist timer so a lost window update cannot stall the
        // connection forever.
        if self.snd_una == self.snd_nxt
            && self.peer_wnd == 0
            && (!self.tx.is_empty() || self.close_requested)
        {
            if !matches!(self.timer, ConnTimer::Persist { .. }) {
                self.timer = ConnTimer::arm_persist(at);
            }
        } else if matches!(self.timer, ConnTimer::Persist { .. }) {
            self.timer = ConnTimer::Idle;
        }

        if self.ack_needed {
            self.ack_needed = false;
            self.emit_segment(
                router,
                OutSeg {
                    seq: self.snd_nxt,
                    ack: self.rcv_nxt,
                    flags: ACK,
                    mss: None,
                    payload: &[],
                },
                out,
            );
        }
    }

    fn transition_on_fin_sent(&mut self) {
        self.state = match self.state {
            ConnState::Established => ConnState::FinWait1,
            ConnState::CloseWait => ConnState::LastAck,
            other => other,
        };
    }

    /// Handles a fired [`ConnTimer::Retransmit`] timeout. Returns true if the connection should
    /// be aborted and removed.
    fn on_retransmit_timeout(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        rto_ps: u64,
        retries: u8,
        out: &mut Vec<SegmentOut>,
    ) -> bool {
        if self.state != ConnState::SynReceived && self.snd_una == self.snd_nxt {
            self.timer = ConnTimer::Idle;
            return false;
        }
        if retries >= MAX_RETRIES {
            return true;
        }
        let next_rto = rto_ps.saturating_mul(2).min(MAX_RTO_PS);
        self.timer = match add_time(at, next_rto) {
            Some(deadline) => ConnTimer::Retransmit {
                deadline,
                rto_ps: next_rto,
                retries: retries + 1,
            },
            None => ConnTimer::Idle,
        };
        if self.state == ConnState::SynReceived {
            self.emit_syn_ack(router, out);
            return false;
        }
        let in_flight_data = self.sent_data_bytes();
        if in_flight_data > 0 {
            let chunk = in_flight_data.min(usize::from(self.peer_mss).max(1));
            let mut buf = Vec::with_capacity(chunk);
            for i in 0..chunk {
                buf.push(self.tx[i]);
            }
            let mut flags = ACK;
            if chunk == self.tx.len() {
                flags |= PSH;
            }
            if self.fin_sent && chunk == in_flight_data {
                flags |= FIN;
            }
            self.emit_segment(
                router,
                OutSeg {
                    seq: self.snd_una,
                    ack: self.rcv_nxt,
                    flags,
                    mss: None,
                    payload: &buf,
                },
                out,
            );
        } else if self.fin_sent {
            self.emit_segment(
                router,
                OutSeg {
                    seq: self.snd_una,
                    ack: self.rcv_nxt,
                    flags: FIN | ACK,
                    mss: None,
                    payload: &[],
                },
                out,
            );
        }
        false
    }

    /// Sends another copy of in-flight data, and of a FIN already on the wire, that fits in the
    /// peer window. `snd_nxt` stays put: the peer is being offered bytes it has not acknowledged.
    fn retransmit_in_window(&mut self, router: Ipv4Addr, out: &mut Vec<SegmentOut>) {
        let data = self.sent_data_bytes();
        let mss = usize::from(self.peer_mss).max(1);
        let mut room = usize::from(self.peer_wnd);
        let mut off = 0usize;
        while off < data && room > 0 {
            let chunk = (data - off).min(mss).min(room);
            let mut buf = Vec::with_capacity(chunk);
            for i in off..off + chunk {
                buf.push(self.tx[i]);
            }
            let seq = self.snd_una.wrapping_add(off as u32);
            off += chunk;
            room -= chunk;
            let mut flags = ACK;
            if off == self.tx.len() {
                flags |= PSH;
            }
            if self.fin_sent && off == data && room > 0 {
                flags |= FIN;
                room = 0;
            }
            self.ack_needed = false;
            self.emit_segment(
                router,
                OutSeg {
                    seq,
                    ack: self.rcv_nxt,
                    flags,
                    mss: None,
                    payload: &buf,
                },
                out,
            );
        }
        if self.fin_sent && off == data && room > 0 {
            self.ack_needed = false;
            self.emit_segment(
                router,
                OutSeg {
                    seq: self.snd_una.wrapping_add(data as u32),
                    ack: self.rcv_nxt,
                    flags: FIN | ACK,
                    mss: None,
                    payload: &[],
                },
                out,
            );
        }
    }

    /// Handles a fired [`ConnTimer::Persist`] timeout. Returns true if the connection should be
    /// aborted and removed after [`MAX_UNANSWERED_PROBES`] consecutive unanswered probes.
    fn on_persist_timeout(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        backoff_ps: u64,
        unanswered: u8,
        out: &mut Vec<SegmentOut>,
    ) -> bool {
        if self.snd_una != self.snd_nxt
            || self.peer_wnd != 0
            || (self.tx.is_empty() && !self.close_requested)
        {
            self.timer = ConnTimer::Idle;
            return false;
        }
        if unanswered >= MAX_UNANSWERED_PROBES {
            return true;
        }
        let next_backoff = backoff_ps.saturating_mul(2).min(MAX_PERSIST_PS);
        self.timer = match add_time(at, next_backoff) {
            Some(deadline) => ConnTimer::Persist {
                deadline,
                backoff_ps: next_backoff,
                unanswered: unanswered + 1,
            },
            None => ConnTimer::Idle,
        };
        // Zero-window probe: 0-byte ACK at snd_nxt - 1 prompts a window ACK.
        self.emit_segment(
            router,
            OutSeg {
                seq: self.snd_nxt.wrapping_sub(1),
                ack: self.rcv_nxt,
                flags: ACK,
                mss: None,
                payload: &[],
            },
            out,
        );
        false
    }
}

/// Server-side TCP state for the subnet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tcp {
    /// Listening ports, kept sorted and deduplicated.
    listeners: Vec<u16>,
    /// Ports the application opened. HTTP and the broker listen on ports that are absent
    /// here, so releasing an application port leaves those listeners up.
    app_ports: Vec<u16>,
    next_id: u64,
    isn: u32,
    conns: Vec<Connection>,
    accepted: VecDeque<(u16, TcpId)>,
}

impl Default for Tcp {
    fn default() -> Tcp {
        Tcp::new()
    }
}

impl Tcp {
    pub(crate) fn new() -> Tcp {
        let isn = u32::from_be_bytes([SEED[0], SEED[1], SEED[2], SEED[3]]);
        Tcp {
            listeners: Vec::new(),
            app_ports: Vec::new(),
            next_id: 1,
            isn,
            conns: Vec::new(),
            accepted: VecDeque::new(),
        }
    }

    pub(crate) fn listen(&mut self, port: u16) {
        if port == 0 {
            return;
        }
        if let Err(pos) = self.listeners.binary_search(&port) {
            self.listeners.insert(pos, port);
        }
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn unlisten(&mut self, port: u16) {
        if let Ok(pos) = self.listeners.binary_search(&port) {
            self.listeners.remove(pos);
        }
    }

    /// Opens `port` for the application. Port 0 is ignored. Opening it twice is one listener.
    pub(crate) fn listen_app(&mut self, port: u16) {
        if port == 0 {
            return;
        }
        self.listen(port);
        if let Err(pos) = self.app_ports.binary_search(&port) {
            self.app_ports.insert(pos, port);
        }
    }

    /// Closes `port` when the application opened it. A host or broker port stays listening.
    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn unlisten_app(&mut self, port: u16) -> bool {
        let Ok(pos) = self.app_ports.binary_search(&port) else {
            return false;
        };
        self.app_ports.remove(pos);
        self.unlisten(port);
        true
    }

    pub(crate) fn is_listening(&self, port: u16) -> bool {
        self.listeners.binary_search(&port).is_ok()
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn is_app_port(&self, port: u16) -> bool {
        self.app_ports.binary_search(&port).is_ok()
    }

    pub(crate) fn accept(&mut self, port: u16) -> Option<TcpId> {
        let pos = self.accepted.iter().position(|&(p, _)| p == port)?;
        let (_, id) = self.accepted.remove(pos)?;
        Some(id)
    }

    pub(crate) fn peer(&self, id: TcpId) -> Option<TcpPeer> {
        self.conn(id).map(Connection::peer)
    }

    #[cfg(any(test, feature = "test-api"))]
    pub(crate) fn readable(&self, id: TcpId) -> usize {
        self.conn(id).map_or(0, |c| c.rx.len())
    }

    pub(crate) fn peer_closed(&self, id: TcpId) -> bool {
        self.conn(id).is_none_or(|c| c.peer_fin)
    }

    pub(crate) fn is_open(&self, id: TcpId) -> bool {
        self.conn(id).is_some_and(|c| {
            matches!(
                c.state,
                ConnState::Established
                    | ConnState::CloseWait
                    | ConnState::FinWait1
                    | ConnState::FinWait2
            )
        })
    }

    /// Drains received in-order bytes from `id` and emits a window update ACK if reading reopened
    /// a shrunk receive window.
    pub(crate) fn read(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        id: TcpId,
        out: &mut Vec<SegmentOut>,
    ) -> Vec<u8> {
        let Some(conn) = self.conn_mut(id) else {
            return Vec::new();
        };
        let bytes: Vec<u8> = conn.rx.drain(..).collect();
        if !bytes.is_empty()
            && !conn.peer_fin
            && conn.advertised_wnd < conn.peer_mss
            && conn.rcv_wnd() >= conn.peer_mss
        {
            conn.ack_needed = true;
            conn.flush(at, router, out);
        }
        bytes
    }

    /// Queues `data` to send on `id` and flushes segments up to the window cap.
    pub(crate) fn write(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        id: TcpId,
        data: &[u8],
        out: &mut Vec<SegmentOut>,
    ) -> usize {
        let Some(conn) = self.conn_mut(id) else {
            return 0;
        };
        if !matches!(conn.state, ConnState::Established | ConnState::CloseWait)
            || conn.close_requested
        {
            return 0;
        }
        if data.is_empty() {
            return 0;
        }
        conn.tx.extend(data);
        conn.flush(at, router, out);
        data.len()
    }

    /// Requests a graceful close of the server's write half on `id`.
    pub(crate) fn close(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        id: TcpId,
        out: &mut Vec<SegmentOut>,
    ) {
        let Some(conn) = self.conn_mut(id) else {
            return;
        };
        if matches!(conn.state, ConnState::Established | ConnState::CloseWait)
            && !conn.close_requested
        {
            conn.close_requested = true;
            conn.flush(at, router, out);
        }
    }

    /// Aborts `id` immediately with RST+ACK and removes the connection.
    pub(crate) fn abort(&mut self, router: Ipv4Addr, id: TcpId, out: &mut Vec<SegmentOut>) {
        let Some(idx) = self.conns.iter().position(|c| c.id == id) else {
            return;
        };
        let mut conn = self.conns.remove(idx);
        self.accepted.retain(|&(_, cid)| cid != id);
        conn.emit_segment(
            router,
            OutSeg {
                seq: conn.snd_nxt,
                ack: conn.rcv_nxt,
                flags: RST | ACK,
                mss: None,
                payload: &[],
            },
            out,
        );
    }

    /// Earliest pending retransmission, persist, FIN-WAIT-2, or TIME-WAIT deadline across all
    /// connections.
    pub(crate) fn next_deadline(&self) -> Option<Time> {
        self.conns.iter().filter_map(|c| c.timer.deadline()).min()
    }

    /// Processes the earliest connection whose deadline is at or before `at`.
    pub(crate) fn on_timeout(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        out: &mut Vec<SegmentOut>,
    ) -> bool {
        let Some(idx) = self
            .conns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.timer.deadline().map(|d| (d, i)))
            .min_by_key(|&(d, _)| d)
            .filter(|&(d, _)| d <= at)
            .map(|(_, i)| i)
        else {
            return false;
        };

        let remove = {
            let conn = &mut self.conns[idx];
            match conn.timer {
                ConnTimer::Idle => false,
                ConnTimer::FinWait2 { .. } | ConnTimer::TimeWait { .. } => true,
                ConnTimer::Retransmit {
                    rto_ps, retries, ..
                } => conn.on_retransmit_timeout(at, router, rto_ps, retries, out),
                ConnTimer::Persist {
                    backoff_ps,
                    unanswered,
                    ..
                } => conn.on_persist_timeout(at, router, backoff_ps, unanswered, out),
            }
        };

        if remove {
            self.remove_at(idx);
        }
        true
    }

    /// Processes one incoming IPv4 TCP payload addressed to the router.
    pub(crate) fn receive(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        sta: Mac,
        peer_ip: Ipv4Addr,
        bytes: &[u8],
        out: &mut Vec<SegmentOut>,
    ) {
        let Some(seg) = Segment::parse(peer_ip, router, bytes) else {
            return;
        };

        let existing = self.conns.iter().position(|c| {
            c.peer_ip == peer_ip && c.peer_port == seg.src_port && c.local_port == seg.dst_port
        });

        let Some(idx) = existing else {
            self.receive_unmatched(at, router, sta, peer_ip, &seg, out);
            return;
        };

        // A fresh SYN arriving on a TIME-WAIT 4-tuple with a newer sequence number reopens it.
        if self.conns[idx].state == ConnState::TimeWait
            && seg.flags & (SYN | ACK | RST) == SYN
            && seq_gt(seg.seq, self.conns[idx].rcv_nxt)
        {
            self.remove_at(idx);
            self.receive_unmatched(at, router, sta, peer_ip, &seg, out);
            return;
        }

        self.receive_existing(at, router, sta, idx, &seg, out);
    }

    fn receive_unmatched(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        sta: Mac,
        peer_ip: Ipv4Addr,
        seg: &Segment<'_>,
        out: &mut Vec<SegmentOut>,
    ) {
        // Never reply to a RST with a RST (RFC 9293 3.5.2).
        if seg.flags & RST != 0 {
            return;
        }
        if seg.flags & (SYN | ACK) == SYN && self.is_listening(seg.dst_port) {
            if self.conns.len() >= MAX_CONNECTIONS {
                // Reclaim the oldest TIME-WAIT slot before refusing.
                if let Some(tw) = self
                    .conns
                    .iter()
                    .position(|c| c.state == ConnState::TimeWait)
                {
                    self.remove_at(tw);
                } else {
                    send_rst_for(router, sta, peer_ip, seg, out);
                    return;
                }
            }
            let id = TcpId(self.next_id);
            self.next_id += 1;
            let isn = self.isn;
            self.isn = self.isn.wrapping_add(0x0100_0001);
            let peer_mss = seg.mss.map_or(DEFAULT_PEER_MSS, |m| m.min(MSS));
            let rcv_nxt = seg.seq.wrapping_add(1);
            let mut conn = Connection {
                id,
                sta,
                peer_ip,
                peer_port: seg.src_port,
                local_port: seg.dst_port,
                state: ConnState::SynReceived,
                rcv_nxt,
                rx: VecDeque::new(),
                peer_fin: false,
                advertised_wnd: RX_WINDOW as u16,
                snd_una: isn,
                snd_nxt: isn.wrapping_add(1),
                snd_wl1: seg.seq,
                snd_wl2: isn,
                peer_wnd: seg.window,
                peer_mss,
                tx: VecDeque::new(),
                syn_unacked: true,
                close_requested: false,
                fin_sent: false,
                ack_needed: false,
                timer: ConnTimer::arm_retransmit(at),
            };
            conn.emit_syn_ack(router, out);
            self.conns.push(conn);
        } else {
            send_rst_for(router, sta, peer_ip, seg, out);
        }
    }

    fn receive_existing(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        sta: Mac,
        idx: usize,
        seg: &Segment<'_>,
        out: &mut Vec<SegmentOut>,
    ) {
        self.conns[idx].sta = sta;

        if self.conns[idx].state == ConnState::SynReceived {
            self.receive_syn_received(at, router, idx, seg, out);
            return;
        }

        // 1. RST check (RFC 9293 3.10.7.4).
        if seg.flags & RST != 0 {
            let conn = &self.conns[idx];
            let wnd = u32::from(conn.rcv_wnd());
            let in_window =
                seq_ge(seg.seq, conn.rcv_nxt) && seq_le(seg.seq, conn.rcv_nxt.wrapping_add(wnd));
            if in_window {
                self.remove_at(idx);
            }
            return;
        }

        // 2. SYN in a synchronized state gets a challenge ACK.
        if seg.flags & SYN != 0 {
            let conn = &mut self.conns[idx];
            conn.emit_segment(
                router,
                OutSeg {
                    seq: conn.snd_nxt,
                    ack: conn.rcv_nxt,
                    flags: ACK,
                    mss: None,
                    payload: &[],
                },
                out,
            );
            return;
        }

        // 3. Segments without ACK are ignored in synchronized states.
        if seg.flags & ACK == 0 {
            return;
        }

        // 4. Process ACK.
        let closed = {
            let conn = &mut self.conns[idx];
            if seq_gt(seg.ack, conn.snd_nxt) {
                // ACK for unsent data: reply with current state and drop segment.
                conn.emit_segment(
                    router,
                    OutSeg {
                        seq: conn.snd_nxt,
                        ack: conn.rcv_nxt,
                        flags: ACK,
                        mss: None,
                        payload: &[],
                    },
                    out,
                );
                return;
            }
            let mut closed = false;
            if seq_gt(seg.ack, conn.snd_una) {
                let acked = seg.ack.wrapping_sub(conn.snd_una) as usize;
                let data_acked = acked.min(conn.tx.len());
                conn.tx.drain(..data_acked);
                let fin_acked = conn.fin_sent && acked > data_acked;
                conn.snd_una = seg.ack;
                conn.timer = if conn.snd_una == conn.snd_nxt {
                    ConnTimer::Idle
                } else {
                    ConnTimer::arm_retransmit(at)
                };
                if fin_acked {
                    conn.fin_sent = false;
                    match conn.state {
                        ConnState::FinWait1 => {
                            conn.state = ConnState::FinWait2;
                            conn.timer = ConnTimer::arm_fin_wait_2(at);
                        }
                        ConnState::Closing => {
                            conn.state = ConnState::TimeWait;
                            conn.timer = ConnTimer::arm_time_wait(at);
                        }
                        ConnState::LastAck => {
                            closed = true;
                        }
                        _ => {}
                    }
                }
            }
            if seq_ge(seg.ack, conn.snd_una) {
                let prev_wnd = conn.peer_wnd;
                conn.update_peer_window(seg);
                if conn.peer_wnd == 0 {
                    // An answer to a zero window clears the failure count and keeps the
                    // backoff. Retransmissions of data still in flight are probes too.
                    if let ConnTimer::Persist { unanswered, .. } = &mut conn.timer {
                        *unanswered = 0;
                    }
                    if conn.snd_una != conn.snd_nxt
                        && let ConnTimer::Retransmit { retries, .. } = &mut conn.timer
                    {
                        *retries = 0;
                    }
                } else if prev_wnd == 0 && conn.snd_una != conn.snd_nxt {
                    // The window just opened over bytes the peer has not accepted.
                    // One copy now; a lost copy uses a fresh retransmission timeout.
                    conn.retransmit_in_window(router, out);
                    conn.timer = ConnTimer::arm_retransmit(at);
                } else if matches!(conn.timer, ConnTimer::Persist { .. }) {
                    conn.timer = ConnTimer::Idle;
                }
            }
            closed
        };

        if closed {
            self.remove_at(idx);
            return;
        }

        // 5. Process keepalive probe, in-order payload, and FIN.
        let conn = &mut self.conns[idx];
        let is_keepalive = seg.seq == conn.rcv_nxt.wrapping_sub(1)
            && seg.payload.len() <= 1
            && seg.flags & FIN == 0;
        if is_keepalive {
            conn.ack_needed = true;
            conn.flush(at, router, out);
            return;
        }

        let seg_end = seg.seq.wrapping_add(seg.payload.len() as u32);
        let mut all_payload_accepted = false;

        if matches!(
            conn.state,
            ConnState::Established | ConnState::FinWait1 | ConnState::FinWait2
        ) {
            if !seg.payload.is_empty() {
                if seg.seq == conn.rcv_nxt {
                    let room = RX_WINDOW.saturating_sub(conn.rx.len());
                    let take = seg.payload.len().min(room);
                    if take > 0 {
                        conn.rx.extend(&seg.payload[..take]);
                        conn.rcv_nxt = conn.rcv_nxt.wrapping_add(take as u32);
                    }
                    conn.ack_needed = true;
                    all_payload_accepted = take == seg.payload.len();
                } else if seq_lt(seg.seq, conn.rcv_nxt) && seq_gt(seg_end, conn.rcv_nxt) {
                    let skip = conn.rcv_nxt.wrapping_sub(seg.seq) as usize;
                    let fresh = &seg.payload[skip..];
                    let room = RX_WINDOW.saturating_sub(conn.rx.len());
                    let take = fresh.len().min(room);
                    if take > 0 {
                        conn.rx.extend(&fresh[..take]);
                        conn.rcv_nxt = conn.rcv_nxt.wrapping_add(take as u32);
                    }
                    conn.ack_needed = true;
                    all_payload_accepted = take == fresh.len();
                } else {
                    // Duplicate or out-of-order segment: send ACK with our current rcv_nxt.
                    conn.ack_needed = true;
                }
            } else if seg.seq == conn.rcv_nxt {
                all_payload_accepted = true;
            } else if seq_gt(seg.seq, conn.rcv_nxt) {
                conn.ack_needed = true;
            }
        } else if !seg.payload.is_empty() || seg.flags & FIN != 0 {
            conn.ack_needed = true;
        }

        // 6. Process FIN.
        if seg.flags & FIN != 0 {
            if all_payload_accepted && !conn.peer_fin && seg_end == conn.rcv_nxt {
                conn.rcv_nxt = conn.rcv_nxt.wrapping_add(1);
                conn.peer_fin = true;
                conn.ack_needed = true;
                match conn.state {
                    ConnState::Established => conn.state = ConnState::CloseWait,
                    ConnState::FinWait1 => conn.state = ConnState::Closing,
                    ConnState::FinWait2 => {
                        conn.state = ConnState::TimeWait;
                        conn.timer = ConnTimer::arm_time_wait(at);
                    }
                    _ => {}
                }
            } else {
                // Duplicate or out-of-order FIN: acknowledge current rcv_nxt.
                conn.ack_needed = true;
                if conn.state == ConnState::TimeWait {
                    conn.timer = ConnTimer::arm_time_wait(at);
                }
            }
        }

        conn.flush(at, router, out);
    }

    fn receive_syn_received(
        &mut self,
        at: Time,
        router: Ipv4Addr,
        idx: usize,
        seg: &Segment<'_>,
        out: &mut Vec<SegmentOut>,
    ) {
        if seg.flags & RST != 0 {
            if seg.seq == self.conns[idx].rcv_nxt {
                self.remove_at(idx);
            }
            return;
        }
        if seg.flags & (SYN | ACK) == SYN {
            // Retransmitted SYN: re-send SYN+ACK with the same ISN.
            if seg.seq == self.conns[idx].rcv_nxt.wrapping_sub(1) {
                self.conns[idx].emit_syn_ack(router, out);
            }
            return;
        }
        if seg.flags & ACK == 0 {
            return;
        }
        if seg.ack != self.conns[idx].snd_nxt {
            // Unacceptable ACK in SYN-RECEIVED gets RST with seq = seg.ack (RFC 9293 3.10.7.4).
            let peer_ip = self.conns[idx].peer_ip;
            let sta = self.conns[idx].sta;
            send_rst_for(router, sta, peer_ip, seg, out);
            return;
        }

        let (port, id) = {
            let conn = &mut self.conns[idx];
            conn.syn_unacked = false;
            conn.snd_una = conn.snd_nxt;
            conn.state = ConnState::Established;
            conn.timer = ConnTimer::Idle;
            conn.peer_wnd = seg.window;
            conn.snd_wl1 = seg.seq;
            conn.snd_wl2 = seg.ack;
            (conn.local_port, conn.id)
        };
        self.accepted.push_back((port, id));

        // Process any payload or FIN carried on the handshake-completing ACK.
        if !seg.payload.is_empty() || seg.flags & FIN != 0 {
            let sta = self.conns[idx].sta;
            self.receive_existing(at, router, sta, idx, seg, out);
        }
    }

    fn conn(&self, id: TcpId) -> Option<&Connection> {
        self.conns.iter().find(|c| c.id == id)
    }

    fn conn_mut(&mut self, id: TcpId) -> Option<&mut Connection> {
        self.conns.iter_mut().find(|c| c.id == id)
    }

    fn remove_at(&mut self, idx: usize) {
        let id = self.conns.remove(idx).id;
        self.accepted.retain(|&(_, cid)| cid != id);
    }
}

/// Emits RST or RST+ACK for a segment with no matching connection (RFC 9293 3.5.2).
fn send_rst_for(
    router: Ipv4Addr,
    sta: Mac,
    peer_ip: Ipv4Addr,
    seg: &Segment<'_>,
    out: &mut Vec<SegmentOut>,
) {
    let (seq, ack, flags) = if seg.flags & ACK != 0 {
        (seg.ack, 0, RST)
    } else {
        let len = (seg.payload.len() as u32)
            .wrapping_add(u32::from(seg.flags & SYN != 0))
            .wrapping_add(u32::from(seg.flags & FIN != 0));
        (0, seg.seq.wrapping_add(len), RST | ACK)
    };
    let bytes = build_segment(
        router,
        seg.dst_port,
        peer_ip,
        seg.src_port,
        0,
        OutSeg {
            seq,
            ack,
            flags,
            mss: None,
            payload: &[],
        },
    );
    out.push(SegmentOut {
        sta,
        dst_ip: peer_ip,
        payload: bytes,
    });
}

fn build_segment(
    src_ip: Ipv4Addr,
    src_port: u16,
    dst_ip: Ipv4Addr,
    dst_port: u16,
    window: u16,
    seg: OutSeg<'_>,
) -> Vec<u8> {
    let header_len = if seg.mss.is_some() { 24 } else { 20 };
    let data_offset = ((header_len / 4) as u8) << 4;
    let mut out = Vec::with_capacity(header_len + seg.payload.len());
    out.extend(src_port.to_be_bytes());
    out.extend(dst_port.to_be_bytes());
    out.extend(seg.seq.to_be_bytes());
    out.extend(seg.ack.to_be_bytes());
    out.push(data_offset);
    out.push(seg.flags);
    out.extend(window.to_be_bytes());
    out.extend([0, 0]); // checksum placeholder
    out.extend([0, 0]); // urgent pointer
    if let Some(mss) = seg.mss {
        out.extend([2, 4]);
        out.extend(mss.to_be_bytes());
    }
    out.extend(seg.payload);
    let sum = checksum(&[&pseudo_header(src_ip, dst_ip, TCP, out.len()), &out]);
    out[16..18].copy_from_slice(&sum.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subnet::tests::STA;

    const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);
    const CLIENT: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 100);

    fn ms(n: u64) -> Time {
        Time::from_ps(n * MS)
    }

    #[allow(clippy::too_many_arguments)]
    fn client_seg(
        sport: u16,
        dport: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        wnd: u16,
        mss: Option<u16>,
        payload: &[u8],
    ) -> Vec<u8> {
        build_segment(
            CLIENT,
            sport,
            ROUTER,
            dport,
            wnd,
            OutSeg {
                seq,
                ack,
                flags,
                mss,
                payload,
            },
        )
    }

    fn parse_server<'a>(seg: &'a SegmentOut) -> Segment<'a> {
        assert_eq!(seg.sta, STA);
        assert_eq!(seg.dst_ip, CLIENT);
        Segment::parse(ROUTER, CLIENT, &seg.payload).expect("valid server TCP segment")
    }

    fn handshake(
        tcp: &mut Tcp,
        sport: u16,
        dport: u16,
        client_isn: u32,
        wnd: u16,
        mss: Option<u16>,
    ) -> (TcpId, u32) {
        let mut out = Vec::new();
        let syn = client_seg(sport, dport, client_isn, 0, SYN, wnd, mss, &[]);
        tcp.receive(ms(10), ROUTER, STA, CLIENT, &syn, &mut out);
        assert_eq!(out.len(), 1);
        let sa = parse_server(&out[0]);
        assert_eq!(sa.flags, SYN | ACK);
        assert_eq!(sa.ack, client_isn.wrapping_add(1));
        assert_eq!(sa.mss, Some(MSS));
        let server_isn = sa.seq;

        out.clear();
        let ack = client_seg(
            sport,
            dport,
            client_isn.wrapping_add(1),
            server_isn.wrapping_add(1),
            ACK,
            wnd,
            None,
            &[],
        );
        tcp.receive(ms(11), ROUTER, STA, CLIENT, &ack, &mut out);
        assert!(out.is_empty());
        let id = tcp.accept(dport).expect("accepted connection");
        assert_eq!(
            tcp.peer(id),
            Some(TcpPeer {
                sta: STA,
                ip: CLIENT,
                port: sport,
                local_port: dport,
            })
        );
        (id, server_isn.wrapping_add(1))
    }

    #[test]
    fn handshake_data_exchange_and_fin_teardown() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        let (id, mut srv_seq) = handshake(&mut tcp, 40000, 7000, 1000, 5760, Some(1436));
        let mut cli_seq = 1001u32;

        // Client sends data in two segments.
        let mut out = Vec::new();
        let p1 = client_seg(
            40000,
            7000,
            cli_seq,
            srv_seq,
            PSH | ACK,
            5760,
            None,
            b"hello ",
        );
        tcp.receive(ms(20), ROUTER, STA, CLIENT, &p1, &mut out);
        cli_seq = cli_seq.wrapping_add(6);
        assert_eq!(out.len(), 1);
        assert_eq!(parse_server(&out[0]).ack, cli_seq);

        out.clear();
        let p2 = client_seg(
            40000,
            7000,
            cli_seq,
            srv_seq,
            PSH | ACK,
            5760,
            None,
            b"world",
        );
        tcp.receive(ms(21), ROUTER, STA, CLIENT, &p2, &mut out);
        cli_seq = cli_seq.wrapping_add(5);
        assert_eq!(out.len(), 1);
        assert_eq!(parse_server(&out[0]).ack, cli_seq);

        out.clear();
        assert_eq!(tcp.read(ms(22), ROUTER, id, &mut out), b"hello world");
        assert!(out.is_empty());

        // Server writes reply and closes; client ACKs and sends FIN.
        assert_eq!(tcp.write(ms(25), ROUTER, id, b"reply", &mut out), 5);
        assert_eq!(out.len(), 1);
        let r = parse_server(&out[0]);
        assert_eq!(
            (r.seq, r.ack, r.flags, r.payload),
            (srv_seq, cli_seq, PSH | ACK, &b"reply"[..])
        );
        srv_seq = srv_seq.wrapping_add(5);

        out.clear();
        tcp.close(ms(26), ROUTER, id, &mut out);
        assert_eq!(out.len(), 1);
        let fin = parse_server(&out[0]);
        assert_eq!((fin.seq, fin.ack, fin.flags), (srv_seq, cli_seq, FIN | ACK));
        srv_seq = srv_seq.wrapping_add(1);

        // Client ACKs server data + FIN and sends its own FIN.
        out.clear();
        let cfin = client_seg(40000, 7000, cli_seq, srv_seq, FIN | ACK, 5760, None, &[]);
        tcp.receive(ms(30), ROUTER, STA, CLIENT, &cfin, &mut out);
        cli_seq = cli_seq.wrapping_add(1);
        assert_eq!(out.len(), 1);
        let last_ack = parse_server(&out[0]);
        assert_eq!(
            (last_ack.seq, last_ack.ack, last_ack.flags),
            (srv_seq, cli_seq, ACK)
        );
        assert!(tcp.peer_closed(id));

        // Connection stays in TIME-WAIT until TIME_WAIT_PS elapses, then is removed.
        assert_eq!(tcp.next_deadline(), Some(ms(30 + 4000)));
        out.clear();
        assert!(tcp.on_timeout(ms(30 + 4000), ROUTER, &mut out));
        assert!(out.is_empty());
        assert!(tcp.peer(id).is_none());
        assert_eq!(tcp.next_deadline(), None);
    }

    #[test]
    fn in_flight_data_is_capped_at_min_of_peer_window_and_four_mss() {
        // Case 1: large peer window -> capped at 4 * peer_mss.
        let mut tcp = Tcp::new();
        tcp.listen(80);
        let (id, srv_seq) = handshake(&mut tcp, 40001, 80, 500, 32768, Some(1436));
        let payload = vec![0x5a; 10_000];
        let mut out = Vec::new();
        assert_eq!(tcp.write(ms(20), ROUTER, id, &payload, &mut out), 10_000);
        assert_eq!(out.len(), 4, "must cap burst at 4 MSS segments");
        let total_sent: usize = out.iter().map(|s| parse_server(s).payload.len()).sum();
        assert_eq!(total_sent, 4 * usize::from(MSS));

        // ACK all 4 segments -> next burst of remaining 4256 bytes (3 segments) goes out.
        out.clear();
        let ack = client_seg(
            40001,
            80,
            501,
            srv_seq.wrapping_add(total_sent as u32),
            ACK,
            32768,
            None,
            &[],
        );
        tcp.receive(ms(30), ROUTER, STA, CLIENT, &ack, &mut out);
        assert_eq!(out.len(), 3);
        let rest_sent: usize = out.iter().map(|s| parse_server(s).payload.len()).sum();
        assert_eq!(rest_sent, 10_000 - total_sent);

        // Case 2: small peer window (2000 < 4 * 1436) -> capped at peer_wnd.
        let (id2, _) = handshake(&mut tcp, 40002, 80, 900, 2000, Some(1436));
        out.clear();
        tcp.write(ms(40), ROUTER, id2, &payload, &mut out);
        let sent2: Vec<usize> = out.iter().map(|s| parse_server(s).payload.len()).collect();
        assert_eq!(sent2, vec![1436, 564]);
    }

    #[test]
    fn loss_triggers_exponential_backoff_retransmits_and_recovers_on_ack() {
        let mut tcp = Tcp::new();
        tcp.listen(9000);
        let (id, srv_seq) = handshake(&mut tcp, 40003, 9000, 100, 5760, Some(1436));
        let mut out = Vec::new();
        tcp.write(ms(100), ROUTER, id, b"reliable", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(tcp.next_deadline(), Some(ms(600)));

        // Exponential backoff: 500 ms -> 1000 ms -> 2000 ms -> 4000 ms -> 4000 ms.
        let mut expected_at = 600u64;
        for next_delta in [1000u64, 2000, 4000, 4000] {
            out.clear();
            assert!(!tcp.on_timeout(Time::from_ps(expected_at * MS - 1), ROUTER, &mut out));
            assert!(tcp.on_timeout(ms(expected_at), ROUTER, &mut out));
            assert_eq!(out.len(), 1);
            let seg = parse_server(&out[0]);
            assert_eq!((seg.seq, seg.payload), (srv_seq, &b"reliable"[..]));
            expected_at += next_delta;
            assert_eq!(tcp.next_deadline(), Some(ms(expected_at)));
        }

        // Peer finally ACKs -> timer clears and RTO resets.
        out.clear();
        let ack = client_seg(
            40003,
            9000,
            101,
            srv_seq.wrapping_add(8),
            ACK,
            5760,
            None,
            &[],
        );
        tcp.receive(ms(expected_at - 100), ROUTER, STA, CLIENT, &ack, &mut out);
        assert!(out.is_empty());
        assert_eq!(tcp.next_deadline(), None);
    }

    #[test]
    fn closed_port_answers_with_rst_ack_and_ignores_rst() {
        let mut tcp = Tcp::new();
        let mut out = Vec::new();
        let syn = client_seg(41000, 7001, 0x1234_5678, 0, SYN, 5760, Some(1436), &[]);
        tcp.receive(ms(10), ROUTER, STA, CLIENT, &syn, &mut out);
        assert_eq!(out.len(), 1);
        let rst = parse_server(&out[0]);
        assert_eq!(rst.flags, RST | ACK);
        assert_eq!(rst.seq, 0);
        assert_eq!(rst.ack, 0x1234_5679);

        // A RST to a closed port must never elicit a RST.
        out.clear();
        let incoming_rst = client_seg(41000, 7001, 0x1234_5678, 0, RST, 0, None, &[]);
        tcp.receive(ms(11), ROUTER, STA, CLIENT, &incoming_rst, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn keepalive_probe_gets_a_normal_ack_without_corrupting_stream() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        let (id, srv_seq) = handshake(&mut tcp, 42000, 7000, 1000, 5760, Some(1436));
        let mut out = Vec::new();

        // 0-byte and 1-byte keepalive probes at seq == rcv_nxt - 1.
        for payload in [&[][..], &[0x00][..]] {
            out.clear();
            let probe = client_seg(42000, 7000, 1000, srv_seq, ACK, 5760, None, payload);
            tcp.receive(ms(50), ROUTER, STA, CLIENT, &probe, &mut out);
            assert_eq!(out.len(), 1);
            let reply = parse_server(&out[0]);
            assert_eq!((reply.flags, reply.seq, reply.ack), (ACK, srv_seq, 1001));
            assert!(reply.payload.is_empty());
        }
        assert_eq!(tcp.readable(id), 0);
    }

    #[test]
    fn sequence_numbers_wrap_across_u32_max() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        tcp.isn = u32::MAX - 2;
        let (id, srv_seq) = handshake(&mut tcp, 43000, 7000, u32::MAX - 1, 5760, Some(1436));
        assert_eq!(srv_seq, u32::MAX - 1);

        let mut out = Vec::new();
        let seg = client_seg(
            43000,
            7000,
            u32::MAX,
            srv_seq,
            PSH | ACK,
            5760,
            None,
            b"wrap",
        );
        tcp.receive(ms(20), ROUTER, STA, CLIENT, &seg, &mut out);
        assert_eq!(parse_server(&out[0]).ack, 3);
        out.clear();
        assert_eq!(tcp.read(ms(21), ROUTER, id, &mut out), b"wrap");

        tcp.write(ms(22), ROUTER, id, b"abcd", &mut out);
        let sent = parse_server(&out[0]);
        assert_eq!(sent.seq, u32::MAX - 1);
        out.clear();
        let ack = client_seg(43000, 7000, 3, 2, ACK, 5760, None, &[]);
        tcp.receive(ms(23), ROUTER, STA, CLIENT, &ack, &mut out);
        assert_eq!(tcp.next_deadline(), None);
    }

    #[test]
    fn rst_from_peer_and_server_abort_tear_down_immediately() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        let (id1, srv_seq1) = handshake(&mut tcp, 44001, 7000, 100, 5760, Some(1436));
        let mut out = Vec::new();
        let rst = client_seg(44001, 7000, 101, srv_seq1, RST | ACK, 0, None, &[]);
        tcp.receive(ms(20), ROUTER, STA, CLIENT, &rst, &mut out);
        assert!(out.is_empty());
        assert!(!tcp.is_open(id1));
        assert!(tcp.peer(id1).is_none());

        let (id2, srv_seq2) = handshake(&mut tcp, 44002, 7000, 200, 5760, Some(1436));
        tcp.abort(ROUTER, id2, &mut out);
        assert_eq!(out.len(), 1);
        let seg = parse_server(&out[0]);
        assert_eq!((seg.flags, seg.seq, seg.ack), (RST | ACK, srv_seq2, 201));
        assert!(!tcp.is_open(id2));
    }

    #[test]
    fn truncated_and_malformed_options_never_panic() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        let mut out = Vec::new();
        // SYN with malformed option length 0 (must not loop) and length 1.
        for bad_opts in [
            vec![2, 0, 0, 0],
            vec![2, 1, 0, 0],
            vec![2, 255, 5, 0x9c],
            vec![2, 4, 0, 0], // MSS = 0 -> falls back to default 536
        ] {
            let mut seg = vec![0; 24];
            seg[0..2].copy_from_slice(&45000u16.to_be_bytes());
            seg[2..4].copy_from_slice(&7000u16.to_be_bytes());
            seg[4..8].copy_from_slice(&1000u32.to_be_bytes());
            seg[12] = 6 << 4;
            seg[13] = SYN;
            seg[14..16].copy_from_slice(&5760u16.to_be_bytes());
            seg[20..24].copy_from_slice(&bad_opts);
            let sum = checksum(&[&pseudo_header(CLIENT, ROUTER, TCP, seg.len()), &seg]);
            seg[16..18].copy_from_slice(&sum.to_be_bytes());
            let mut t = tcp.clone();
            out.clear();
            t.receive(ms(10), ROUTER, STA, CLIENT, &seg, &mut out);
            assert_eq!(out.len(), 1);
            // Every case yields default peer MSS 536 (never 0).
            assert_eq!(t.conns[0].peer_mss, DEFAULT_PEER_MSS);
        }
    }

    #[test]
    fn fin_wait_2_times_out_silently_after_60s() {
        let mut tcp = Tcp::new();
        tcp.listen(7000);
        let (id, srv_seq) = handshake(&mut tcp, 46000, 7000, 1000, 5760, Some(1436));
        let mut out = Vec::new();
        tcp.close(ms(20), ROUTER, id, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(parse_server(&out[0]).flags, FIN | ACK);

        out.clear();
        let ack = client_seg(
            46000,
            7000,
            1001,
            srv_seq.wrapping_add(1),
            ACK,
            5760,
            None,
            &[],
        );
        tcp.receive(ms(30), ROUTER, STA, CLIENT, &ack, &mut out);
        assert!(out.is_empty());
        assert!(tcp.is_open(id));
        let deadline = Time::from_ps(30 * MS + FIN_WAIT_2_PS);
        assert_eq!(tcp.next_deadline(), Some(deadline));

        assert!(!tcp.on_timeout(Time::from_ps(deadline.as_ps() - 1), ROUTER, &mut out));
        assert!(tcp.peer(id).is_some());

        assert!(tcp.on_timeout(deadline, ROUTER, &mut out));
        assert!(
            out.is_empty(),
            "FIN-WAIT-2 expiry drops silently with no RST"
        );
        assert!(tcp.peer(id).is_none());
        assert_eq!(tcp.next_deadline(), None);

        let late_ack = client_seg(
            46000,
            7000,
            1001,
            srv_seq.wrapping_add(1),
            ACK,
            5760,
            None,
            &[],
        );
        tcp.receive(ms(60_040), ROUTER, STA, CLIENT, &late_ack, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(parse_server(&out[0]).flags, RST);
    }
}
