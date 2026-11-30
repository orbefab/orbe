//! A deterministic TLS 1.2 server (RFC 5246) over a reliable byte stream. It speaks one cipher
//! suite, `TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256` (RFC 5289), with X25519 (RFC 8422) and an
//! `rsa_pkcs1_sha256` signature over its key exchange, and serves the test CA's RSA-2048 leaf for
//! the name the client's `server_name` asks for (RFC 6066 3).
//!
//! It does the extended master secret (RFC 7627) when the client offers it, answers secure
//! renegotiation (RFC 5746) with an empty `renegotiation_info` and refuses every renegotiation,
//! honours `max_fragment_length` (RFC 6066 4), and ignores `session_ticket`, `encrypt_then_mac`
//! and every other extension. It never resumes a session.
//!
//! Its server random and its X25519 key are SHA-256 of a fixed label, a per-connection counter,
//! the client random and the name asked for, so a run makes the same bytes each time. A clone
//! carries every byte of its state, so a rewind to any point of a handshake or a record replays
//! the same bytes.

use orbe_crypto::gcm;
use orbe_crypto::prf::tls12_prf_sha256;
use orbe_crypto::sha256::sha256;
use orbe_crypto::x25519;
use orbe_model::Sha256;

use super::ca::{LeafCerts, leaf_private_key};
use crate::By;

/// The record content types (RFC 5246 6.2.1).
pub(crate) const CHANGE_CIPHER_SPEC: u8 = 20;
pub(crate) const ALERT: u8 = 21;
pub(crate) const HANDSHAKE: u8 = 22;
pub(crate) const APPLICATION_DATA: u8 = 23;

/// TLS 1.2, `{3, 3}`.
pub(crate) const VERSION: u16 = 0x0303;
/// The most plaintext one record carries (RFC 5246 6.2.1).
pub const MAX_PLAINTEXT: usize = 1 << 14;
/// What AES-GCM adds to a record: the 8-byte explicit nonce and the 16-byte tag (RFC 5288 3).
pub(crate) const GCM_OVERHEAD: usize = 8 + gcm::TAG_LEN;
/// The longest handshake message it reassembles. A ClientHello is far shorter.
pub const MAX_HANDSHAKE_MESSAGE: usize = 1 << 14;

/// `TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256` (RFC 5289 3.2).
pub const SUITE: u16 = 0xc02f;
/// `TLS_EMPTY_RENEGOTIATION_INFO_SCSV` (RFC 5746 3.3).
const EMPTY_RENEGOTIATION_INFO_SCSV: u16 = 0x00ff;
/// The `x25519` named group (RFC 8422 5.1.1).
pub const X25519: u16 = 0x001d;
/// `rsa_pkcs1_sha256`, hash 4 with signature 1 (RFC 5246 7.4.1.4.1).
pub const RSA_PKCS1_SHA256: u16 = 0x0401;
/// The `named_curve` ECCurveType (RFC 8422 5.4).
const NAMED_CURVE: u8 = 3;

// Handshake types (RFC 5246 7.4).
const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
const CERTIFICATE: u8 = 11;
const SERVER_KEY_EXCHANGE: u8 = 12;
const SERVER_HELLO_DONE: u8 = 14;
const CLIENT_KEY_EXCHANGE: u8 = 16;
const FINISHED: u8 = 20;

// Extension types.
const EXT_SERVER_NAME: u16 = 0x0000;
const EXT_MAX_FRAGMENT_LENGTH: u16 = 0x0001;
const EXT_SUPPORTED_GROUPS: u16 = 0x000a;
const EXT_EC_POINT_FORMATS: u16 = 0x000b;
const EXT_SIGNATURE_ALGORITHMS: u16 = 0x000d;
const EXT_EXTENDED_MASTER_SECRET: u16 = 0x0017;
const EXT_RENEGOTIATION_INFO: u16 = 0xff01;

/// The uncompressed point format (RFC 8422 5.1.2).
const UNCOMPRESSED: u8 = 0;

/// The labels its deterministic values are hashed under.
const RANDOM_LABEL: &[u8] = b"orbe-net tls12 server random";
const ECDHE_LABEL: &[u8] = b"orbe-net tls12 server x25519";

/// A TLS alert description (RFC 5246 7.2 and the extensions that add codes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TlsAlert(pub u8);

impl TlsAlert {
    pub const CLOSE_NOTIFY: TlsAlert = TlsAlert(0);
    pub const UNEXPECTED_MESSAGE: TlsAlert = TlsAlert(10);
    pub const BAD_RECORD_MAC: TlsAlert = TlsAlert(20);
    pub const RECORD_OVERFLOW: TlsAlert = TlsAlert(22);
    pub const HANDSHAKE_FAILURE: TlsAlert = TlsAlert(40);
    pub const BAD_CERTIFICATE: TlsAlert = TlsAlert(42);
    pub const UNSUPPORTED_CERTIFICATE: TlsAlert = TlsAlert(43);
    pub const CERTIFICATE_REVOKED: TlsAlert = TlsAlert(44);
    pub const CERTIFICATE_EXPIRED: TlsAlert = TlsAlert(45);
    pub const CERTIFICATE_UNKNOWN: TlsAlert = TlsAlert(46);
    pub const ILLEGAL_PARAMETER: TlsAlert = TlsAlert(47);
    pub const UNKNOWN_CA: TlsAlert = TlsAlert(48);
    pub const ACCESS_DENIED: TlsAlert = TlsAlert(49);
    pub const DECODE_ERROR: TlsAlert = TlsAlert(50);
    pub const DECRYPT_ERROR: TlsAlert = TlsAlert(51);
    pub const PROTOCOL_VERSION: TlsAlert = TlsAlert(70);
    pub const INSUFFICIENT_SECURITY: TlsAlert = TlsAlert(71);
    pub const INTERNAL_ERROR: TlsAlert = TlsAlert(80);
    pub const INAPPROPRIATE_FALLBACK: TlsAlert = TlsAlert(86);
    pub const USER_CANCELED: TlsAlert = TlsAlert(90);
    pub const NO_RENEGOTIATION: TlsAlert = TlsAlert(100);
    pub const UNSUPPORTED_EXTENSION: TlsAlert = TlsAlert(110);
    pub const UNRECOGNIZED_NAME: TlsAlert = TlsAlert(112);

    /// Its name in the registry, such as `unknown_ca`, or `None` for a code it does not name.
    pub const fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            0 => "close_notify",
            10 => "unexpected_message",
            20 => "bad_record_mac",
            21 => "decryption_failed",
            22 => "record_overflow",
            30 => "decompression_failure",
            40 => "handshake_failure",
            41 => "no_certificate",
            42 => "bad_certificate",
            43 => "unsupported_certificate",
            44 => "certificate_revoked",
            45 => "certificate_expired",
            46 => "certificate_unknown",
            47 => "illegal_parameter",
            48 => "unknown_ca",
            49 => "access_denied",
            50 => "decode_error",
            51 => "decrypt_error",
            60 => "export_restriction",
            70 => "protocol_version",
            71 => "insufficient_security",
            80 => "internal_error",
            86 => "inappropriate_fallback",
            90 => "user_canceled",
            100 => "no_renegotiation",
            110 => "unsupported_extension",
            111 => "certificate_unobtainable",
            112 => "unrecognized_name",
            113 => "bad_certificate_status_response",
            114 => "bad_certificate_hash_value",
            115 => "unknown_psk_identity",
            _ => return None,
        })
    }
}

/// An alert's level (RFC 5246 7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlertLevel {
    Warning,
    Fatal,
}

impl AlertLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            AlertLevel::Warning => "warning",
            AlertLevel::Fatal => "fatal",
        }
    }

    const fn byte(self) -> u8 {
        match self {
            AlertLevel::Warning => 1,
            AlertLevel::Fatal => 2,
        }
    }
}

/// Where a connection's handshake has reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    ClientHello,
    ClientKeyExchange,
    ChangeCipherSpec,
    Finished,
    /// The handshake is done, and application data flows both ways.
    Open,
    /// It sent or took a fatal alert, or a `close_notify` each way. It reads nothing more.
    Closed,
}

/// One direction's AES-128-GCM state: its key, its 4-byte implicit salt and its sequence number.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Cipher {
    key: [u8; 16],
    salt: [u8; 4],
    seq: u64,
}

impl Cipher {
    fn nonce(&self, explicit: &[u8; 8]) -> [u8; 12] {
        let mut nonce = [0; 12];
        nonce[..4].copy_from_slice(&self.salt);
        nonce[4..].copy_from_slice(explicit);
        nonce
    }

    /// The additional data of RFC 5246 6.2.3.3: the sequence number, the type, the version and
    /// the plaintext's length.
    fn aad(&self, kind: u8, len: usize) -> [u8; 13] {
        let mut aad = [0; 13];
        aad[..8].copy_from_slice(&self.seq.to_be_bytes());
        aad[8] = kind;
        aad[9..11].copy_from_slice(&VERSION.to_be_bytes());
        aad[11..].copy_from_slice(&(len as u16).to_be_bytes());
        aad
    }
}

/// What the server needs from its network to answer a ClientHello.
pub(crate) struct TlsCtx<'a> {
    pub(crate) certs: &'a LeafCerts,
    /// The name whose leaf it serves when the client names no host it has a leaf for.
    pub(crate) default_host: Option<&'a str>,
}

/// What one call gave: bytes for the stream, application data it opened, alerts each way, and
/// whether the stream should close after the bytes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TlsOut {
    pub(crate) bytes: Vec<u8>,
    pub(crate) app: Vec<u8>,
    /// Each alert in order, by the client ([`By::Station`]) or by the server ([`By::Ap`]).
    pub(crate) alerts: Vec<(By, AlertLevel, TlsAlert)>,
    /// The client sent `close_notify`. The caller answers with [`TlsServer::close_notify`] once
    /// its own last bytes have gone.
    pub(crate) peer_closed: bool,
    /// The connection is over: close the stream once `bytes` have gone.
    pub(crate) close: bool,
}

/// One server-side TLS 1.2 connection, sans I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TlsServer {
    phase: Phase,
    /// The per-connection counter its random values hash.
    counter: u64,
    /// Bytes taken from the stream that do not yet make a whole record.
    rx: Vec<u8>,
    /// Handshake bytes that do not yet make a whole message.
    hs: Vec<u8>,
    /// The running hash of every handshake message so far (RFC 5246 7.4.9).
    transcript: Sha256,
    client_random: [u8; 32],
    server_random: [u8; 32],
    x25519_secret: [u8; 32],
    /// The host name of the client's `server_name`, lowercased, if it sent one.
    sni: Option<String>,
    ems: bool,
    /// The most plaintext a record carries either way: 2^14, or what `max_fragment_length` set.
    max_fragment: usize,
    master: [u8; 48],
    read: Option<Cipher>,
    write: Option<Cipher>,
    /// The client's write keys, from the key block, until its ChangeCipherSpec.
    pending_read: Option<Cipher>,
    /// The server's, until its own ChangeCipherSpec.
    pending_write: Option<Cipher>,
    /// Whether it has sent its ServerHello, after which a record must be `{3, 3}`.
    hello_sent: bool,
    /// Whether it has sent its `close_notify`.
    notified: bool,
    /// Whether the client has sent its `close_notify`, after which it reads nothing more.
    peer_notified: bool,
}

/// Why a step stopped: an alert to send, which ends the connection.
type Fatal = TlsAlert;

impl TlsServer {
    /// A connection waiting for its ClientHello, numbered `counter` among the network's.
    pub(crate) fn new(counter: u64) -> TlsServer {
        TlsServer {
            phase: Phase::ClientHello,
            counter,
            rx: Vec::new(),
            hs: Vec::new(),
            transcript: Sha256::default(),
            client_random: [0; 32],
            server_random: [0; 32],
            x25519_secret: [0; 32],
            sni: None,
            ems: false,
            max_fragment: MAX_PLAINTEXT,
            master: [0; 48],
            read: None,
            write: None,
            pending_read: None,
            pending_write: None,
            hello_sent: false,
            notified: false,
            peer_notified: false,
        }
    }

    /// Whether the handshake is done and the connection still open.
    pub(crate) fn is_open(&self) -> bool {
        self.phase == Phase::Open
    }

    /// Whether it has finished: a fatal alert either way, or `close_notify` sent.
    pub(crate) fn is_closed(&self) -> bool {
        self.phase == Phase::Closed || self.notified
    }

    /// The host name the client asked for, if any.
    pub(crate) fn sni(&self) -> Option<&str> {
        self.sni.as_deref()
    }

    /// Takes bytes from the stream. Whole records are processed at once, and a cut record or
    /// message waits for the rest.
    pub(crate) fn feed(&mut self, ctx: &TlsCtx<'_>, incoming: &[u8], out: &mut TlsOut) {
        if self.phase == Phase::Closed || self.peer_notified {
            return;
        }
        self.rx.extend_from_slice(incoming);
        let mut at = 0;
        while self.phase != Phase::Closed && !self.peer_notified {
            let rest = &self.rx[at..];
            if rest.len() < 5 {
                break;
            }
            let kind = rest[0];
            let version = u16::from_be_bytes([rest[1], rest[2]]);
            let len = usize::from(u16::from_be_bytes([rest[3], rest[4]]));
            if let Err(alert) = self.check_header(kind, version, len) {
                self.fail(alert, out);
                break;
            }
            if rest.len() < 5 + len {
                break;
            }
            let fragment = rest[5..5 + len].to_vec();
            at += 5 + len;
            if let Err(alert) = self.record(ctx, kind, fragment, out) {
                self.fail(alert, out);
            }
        }
        if self.phase == Phase::Closed || self.peer_notified {
            self.rx.clear();
        } else {
            self.rx.drain(..at);
        }
    }

    /// A record header is checked before its body arrives, so a length past the limit never
    /// waits for its bytes.
    fn check_header(&self, kind: u8, version: u16, len: usize) -> Result<(), Fatal> {
        if !matches!(
            kind,
            CHANGE_CIPHER_SPEC | ALERT | HANDSHAKE | APPLICATION_DATA
        ) {
            return Err(TlsAlert::UNEXPECTED_MESSAGE);
        }
        // Before its ServerHello, a server takes any `{3, x}` (RFC 5246 E.1). After it, the
        // record carries the version they agreed.
        if version >> 8 != 3 || (self.hello_sent && version != VERSION) {
            return Err(TlsAlert::PROTOCOL_VERSION);
        }
        let limit = if self.read.is_some() {
            self.max_fragment + GCM_OVERHEAD
        } else {
            self.max_fragment
        };
        if len > limit {
            return Err(TlsAlert::RECORD_OVERFLOW);
        }
        Ok(())
    }

    fn record(
        &mut self,
        ctx: &TlsCtx<'_>,
        kind: u8,
        fragment: Vec<u8>,
        out: &mut TlsOut,
    ) -> Result<(), Fatal> {
        let plain = match &mut self.read {
            Some(cipher) => {
                // Too short for its nonce and tag is a record that does not authenticate.
                if fragment.len() < GCM_OVERHEAD {
                    return Err(TlsAlert::BAD_RECORD_MAC);
                }
                let explicit: [u8; 8] = fragment[..8].try_into().expect("8 bytes");
                let sealed = &fragment[8..];
                let aad = cipher.aad(kind, sealed.len() - gcm::TAG_LEN);
                let plain = gcm::open(&cipher.key, &cipher.nonce(&explicit), &aad, sealed)
                    .ok_or(TlsAlert::BAD_RECORD_MAC)?;
                cipher.seq = cipher.seq.wrapping_add(1);
                if plain.len() > self.max_fragment {
                    return Err(TlsAlert::RECORD_OVERFLOW);
                }
                plain
            }
            None => fragment,
        };
        // Handshake, alert and ChangeCipherSpec records are never empty (RFC 5246 6.2.1).
        if plain.is_empty() && kind != APPLICATION_DATA {
            return Err(TlsAlert::UNEXPECTED_MESSAGE);
        }
        // A handshake message cut across records must end before a record of another kind,
        // other than an alert, comes.
        if !self.hs.is_empty() && !matches!(kind, HANDSHAKE | ALERT) {
            return Err(TlsAlert::UNEXPECTED_MESSAGE);
        }
        match kind {
            HANDSHAKE => self.handshake(ctx, &plain, out),
            CHANGE_CIPHER_SPEC => {
                if self.phase != Phase::ChangeCipherSpec {
                    return Err(TlsAlert::UNEXPECTED_MESSAGE);
                }
                if plain != [1] {
                    return Err(TlsAlert::DECODE_ERROR);
                }
                // The client's sequence numbers start over under its new keys (RFC 5246 6.1).
                self.read = self.pending_read.take();
                self.phase = Phase::Finished;
                Ok(())
            }
            ALERT => self.alert(&plain, out),
            _ => {
                if self.phase != Phase::Open {
                    return Err(TlsAlert::UNEXPECTED_MESSAGE);
                }
                out.app.extend_from_slice(&plain);
                Ok(())
            }
        }
    }

    fn alert(&mut self, plain: &[u8], out: &mut TlsOut) -> Result<(), Fatal> {
        if !plain.len().is_multiple_of(2) {
            return Err(TlsAlert::DECODE_ERROR);
        }
        for pair in plain.chunks(2) {
            let level = match pair[0] {
                1 => AlertLevel::Warning,
                2 => AlertLevel::Fatal,
                _ => return Err(TlsAlert::ILLEGAL_PARAMETER),
            };
            let alert = TlsAlert(pair[1]);
            out.alerts.push((By::Station, level, alert));
            if level == AlertLevel::Fatal {
                // A fatal alert ends the connection with no answer (RFC 5246 7.2.2).
                self.phase = Phase::Closed;
                out.close = true;
                return Ok(());
            }
            if alert == TlsAlert::CLOSE_NOTIFY {
                out.peer_closed = true;
                // Nothing after the client's close_notify is read (RFC 5246 7.2.1).
                self.peer_notified = true;
                if self.phase != Phase::Open {
                    self.phase = Phase::Closed;
                    out.close = true;
                }
                return Ok(());
            }
        }
        Ok(())
    }

    fn handshake(&mut self, ctx: &TlsCtx<'_>, plain: &[u8], out: &mut TlsOut) -> Result<(), Fatal> {
        self.hs.extend_from_slice(plain);
        let mut at = 0;
        loop {
            let rest = &self.hs[at..];
            if rest.len() < 4 {
                break;
            }
            let len = usize::from(rest[1]) << 16 | usize::from(rest[2]) << 8 | usize::from(rest[3]);
            if len > MAX_HANDSHAKE_MESSAGE {
                return Err(TlsAlert::ILLEGAL_PARAMETER);
            }
            if rest.len() < 4 + len {
                break;
            }
            let message = rest[..4 + len].to_vec();
            at += 4 + len;
            self.message(ctx, &message, out)?;
            if self.phase == Phase::Closed {
                break;
            }
        }
        self.hs.drain(..at);
        Ok(())
    }

    fn message(&mut self, ctx: &TlsCtx<'_>, message: &[u8], out: &mut TlsOut) -> Result<(), Fatal> {
        let kind = message[0];
        let body = &message[4..];
        match (self.phase, kind) {
            (Phase::ClientHello, CLIENT_HELLO) => {
                self.transcript.update(message);
                self.client_hello(ctx, body, out)
            }
            (Phase::ClientKeyExchange, CLIENT_KEY_EXCHANGE) => {
                self.transcript.update(message);
                self.client_key_exchange(body)
            }
            (Phase::Finished, FINISHED) => {
                let want = self.verify_data(b"client finished");
                if body.len() != 12 {
                    return Err(TlsAlert::DECODE_ERROR);
                }
                if !constant_time_eq(body, &want) {
                    return Err(TlsAlert::DECRYPT_ERROR);
                }
                self.transcript.update(message);
                self.server_finished(out);
                Ok(())
            }
            (Phase::Open, CLIENT_HELLO) => {
                // It refuses renegotiation with a warning and keeps the connection (RFC 5246
                // 7.2.2, RFC 5746 4.4).
                self.send_alert(AlertLevel::Warning, TlsAlert::NO_RENEGOTIATION, out);
                Ok(())
            }
            _ => Err(TlsAlert::UNEXPECTED_MESSAGE),
        }
    }

    fn client_hello(
        &mut self,
        ctx: &TlsCtx<'_>,
        body: &[u8],
        out: &mut TlsOut,
    ) -> Result<(), Fatal> {
        let hello = ClientHello::parse(body)?;
        // Only TLS 1.2 or later can agree on TLS 1.2 (RFC 5246 E.1).
        if hello.version < VERSION {
            return Err(TlsAlert::PROTOCOL_VERSION);
        }
        if !hello.compression.contains(&0) {
            return Err(TlsAlert::ILLEGAL_PARAMETER);
        }
        if let Some(formats) = &hello.point_formats
            && !formats.contains(&UNCOMPRESSED)
        {
            return Err(TlsAlert::ILLEGAL_PARAMETER);
        }
        // On a first handshake renegotiation_info must be empty (RFC 5746 3.6).
        if let Some(info) = &hello.renegotiation_info
            && !info.is_empty()
        {
            return Err(TlsAlert::HANDSHAKE_FAILURE);
        }
        self.sni = hello.sni.clone();
        if !hello.suites.contains(&SUITE)
            || !hello.groups.as_ref().is_some_and(|g| g.contains(&X25519))
            || !hello
                .signature_algorithms
                .as_ref()
                .is_some_and(|s| s.contains(&RSA_PKCS1_SHA256))
        {
            return Err(TlsAlert::HANDSHAKE_FAILURE);
        }
        let named = self.sni.as_deref().and_then(|host| ctx.certs.get(host));
        let cert = match named {
            Some(cert) => cert.clone(),
            None => ctx
                .default_host
                .and_then(|host| ctx.certs.get(host))
                .ok_or(TlsAlert::INTERNAL_ERROR)?
                .clone(),
        };

        self.client_random = hello.random;
        self.ems = hello.extended_master_secret;
        if let Some(code) = hello.max_fragment_length {
            self.max_fragment = 1 << (8 + code);
        }
        let mut seed = Vec::with_capacity(8 + 32 + self.sni.as_ref().map_or(0, String::len));
        seed.extend(self.counter.to_be_bytes());
        seed.extend(self.client_random);
        seed.extend(self.sni.as_deref().unwrap_or("").as_bytes());
        self.server_random = sha256(&[RANDOM_LABEL, &seed].concat());
        self.x25519_secret = sha256(&[ECDHE_LABEL, &seed].concat());

        let mut flight = Vec::new();

        // ServerHello (RFC 5246 7.4.1.3), with no session ID, so nothing resumes.
        let mut sh = Vec::new();
        sh.extend(VERSION.to_be_bytes());
        sh.extend(self.server_random);
        sh.push(0);
        sh.extend(SUITE.to_be_bytes());
        sh.push(0);
        let mut ext = Vec::new();
        if named.is_some() {
            // An empty server_name says it used the name (RFC 6066 3).
            push_extension(&mut ext, EXT_SERVER_NAME, &[]);
        }
        if let Some(code) = hello.max_fragment_length {
            push_extension(&mut ext, EXT_MAX_FRAGMENT_LENGTH, &[code]);
        }
        if hello.point_formats.is_some() {
            push_extension(&mut ext, EXT_EC_POINT_FORMATS, &[1, UNCOMPRESSED]);
        }
        if self.ems {
            push_extension(&mut ext, EXT_EXTENDED_MASTER_SECRET, &[]);
        }
        if hello.renegotiation_info.is_some()
            || hello.suites.contains(&EMPTY_RENEGOTIATION_INFO_SCSV)
        {
            push_extension(&mut ext, EXT_RENEGOTIATION_INFO, &[0]);
        }
        sh.extend((ext.len() as u16).to_be_bytes());
        sh.extend(ext);
        push_message(&mut flight, SERVER_HELLO, &sh);

        // Certificate: the leaf alone, since the client holds the root (RFC 5246 7.4.2).
        let mut certificate = Vec::with_capacity(6 + cert.len());
        certificate.extend(u24(3 + cert.len()));
        certificate.extend(u24(cert.len()));
        certificate.extend_from_slice(&cert);
        push_message(&mut flight, CERTIFICATE, &certificate);

        // ServerKeyExchange: X25519 parameters signed with rsa_pkcs1_sha256 (RFC 8422 5.4).
        let public = x25519::public_key(self.x25519_secret);
        let mut params = vec![NAMED_CURVE];
        params.extend(X25519.to_be_bytes());
        params.push(32);
        params.extend(public);
        let mut signed = Vec::with_capacity(64 + params.len());
        signed.extend(self.client_random);
        signed.extend(self.server_random);
        signed.extend(&params);
        let signature = leaf_private_key().sign_pkcs1v15_sha256(&signed);
        let mut ske = params;
        ske.extend(RSA_PKCS1_SHA256.to_be_bytes());
        ske.extend((signature.len() as u16).to_be_bytes());
        ske.extend(signature);
        push_message(&mut flight, SERVER_KEY_EXCHANGE, &ske);

        push_message(&mut flight, SERVER_HELLO_DONE, &[]);

        self.transcript.update(&flight);
        self.hello_sent = true;
        self.write_records(HANDSHAKE, &flight, &mut out.bytes);
        self.phase = Phase::ClientKeyExchange;
        Ok(())
    }

    fn client_key_exchange(&mut self, body: &[u8]) -> Result<(), Fatal> {
        // An ECPoint of one length byte and 32 bytes (RFC 8422 5.7).
        if body.len() != 33 || body[0] != 32 {
            return Err(TlsAlert::DECODE_ERROR);
        }
        let peer: [u8; 32] = body[1..].try_into().expect("32 bytes");
        let premaster =
            x25519::diffie_hellman(self.x25519_secret, peer).ok_or(TlsAlert::ILLEGAL_PARAMETER)?;
        if self.ems {
            // The session hash covers every message through this ClientKeyExchange (RFC 7627 4).
            let session_hash = self.transcript.finish();
            tls12_prf_sha256(
                &premaster,
                b"extended master secret",
                &session_hash,
                &mut self.master,
            );
        } else {
            let seed = [self.client_random, self.server_random].concat();
            tls12_prf_sha256(&premaster, b"master secret", &seed, &mut self.master);
        }
        // The key block: the client's key, the server's, then their salts (RFC 5246 6.3).
        let mut block = [0; 40];
        let seed = [self.server_random, self.client_random].concat();
        tls12_prf_sha256(&self.master, b"key expansion", &seed, &mut block);
        let cipher = |key: &[u8], salt: &[u8]| Cipher {
            key: key.try_into().expect("16 bytes"),
            salt: salt.try_into().expect("4 bytes"),
            seq: 0,
        };
        self.pending_read = Some(cipher(&block[..16], &block[32..36]));
        self.pending_write = Some(cipher(&block[16..32], &block[36..40]));
        self.x25519_secret = [0; 32];
        self.phase = Phase::ChangeCipherSpec;
        Ok(())
    }

    fn verify_data(&self, label: &[u8]) -> [u8; 12] {
        let hash = self.transcript.finish();
        let mut out = [0; 12];
        tls12_prf_sha256(&self.master, label, &hash, &mut out);
        out
    }

    fn server_finished(&mut self, out: &mut TlsOut) {
        self.write_records(CHANGE_CIPHER_SPEC, &[1], &mut out.bytes);
        self.write = self.pending_write.take();
        let mut finished = Vec::with_capacity(16);
        push_message(
            &mut finished,
            FINISHED,
            &self.verify_data(b"server finished"),
        );
        self.transcript.update(&finished);
        self.write_records(HANDSHAKE, &finished, &mut out.bytes);
        self.phase = Phase::Open;
    }

    /// Seals `data` as application data records. Nothing goes once it has closed.
    pub(crate) fn send_app(&mut self, data: &[u8], out: &mut Vec<u8>) {
        if self.phase == Phase::Open && !self.notified && !data.is_empty() {
            self.write_records(APPLICATION_DATA, data, out);
        }
    }

    /// Sends `close_notify` once (RFC 5246 7.2.1).
    pub(crate) fn close_notify(&mut self, out: &mut TlsOut) {
        if !self.notified && self.phase != Phase::Closed {
            self.send_alert(AlertLevel::Warning, TlsAlert::CLOSE_NOTIFY, out);
            self.notified = true;
        }
    }

    fn send_alert(&mut self, level: AlertLevel, alert: TlsAlert, out: &mut TlsOut) {
        self.write_records(ALERT, &[level.byte(), alert.0], &mut out.bytes);
        out.alerts.push((By::Ap, level, alert));
    }

    /// Sends the fatal `alert` and closes.
    fn fail(&mut self, alert: TlsAlert, out: &mut TlsOut) {
        if self.phase != Phase::Closed {
            self.send_alert(AlertLevel::Fatal, alert, out);
        }
        self.phase = Phase::Closed;
        self.hs.clear();
        out.close = true;
    }

    /// Writes `data` as records of `kind`, each at most its fragment limit, sealed once its
    /// write keys are on.
    fn write_records(&mut self, kind: u8, data: &[u8], out: &mut Vec<u8>) {
        for chunk in data.chunks(self.max_fragment) {
            match &mut self.write {
                Some(cipher) => {
                    let explicit = cipher.seq.to_be_bytes();
                    let aad = cipher.aad(kind, chunk.len());
                    let sealed = gcm::seal(&cipher.key, &cipher.nonce(&explicit), &aad, chunk);
                    cipher.seq = cipher.seq.wrapping_add(1);
                    out.push(kind);
                    out.extend(VERSION.to_be_bytes());
                    out.extend(((8 + sealed.len()) as u16).to_be_bytes());
                    out.extend(explicit);
                    out.extend(sealed);
                }
                None => {
                    out.push(kind);
                    out.extend(VERSION.to_be_bytes());
                    out.extend((chunk.len() as u16).to_be_bytes());
                    out.extend(chunk);
                }
            }
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn u24(n: usize) -> [u8; 3] {
    let b = (n as u32).to_be_bytes();
    [b[1], b[2], b[3]]
}

fn push_message(out: &mut Vec<u8>, kind: u8, body: &[u8]) {
    out.push(kind);
    out.extend(u24(body.len()));
    out.extend(body);
}

fn push_extension(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
    out.extend(kind.to_be_bytes());
    out.extend((data.len() as u16).to_be_bytes());
    out.extend(data);
}

/// A cursor over a message body that fails with `decode_error` (RFC 5246 7.2.2).
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Fatal> {
        if self.bytes.len() < n {
            return Err(TlsAlert::DECODE_ERROR);
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, Fatal> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, Fatal> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    /// A vector with a `width`-byte length.
    fn vec(&mut self, width: usize) -> Result<&'a [u8], Fatal> {
        let len = match width {
            1 => usize::from(self.u8()?),
            _ => usize::from(self.u16()?),
        };
        self.take(len)
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn done(&self) -> Result<(), Fatal> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(TlsAlert::DECODE_ERROR)
        }
    }
}

/// A list of 16-bit values with an even, non-empty body.
fn u16_list(bytes: &[u8]) -> Result<Vec<u16>, Fatal> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
        return Err(TlsAlert::DECODE_ERROR);
    }
    Ok(bytes
        .chunks(2)
        .map(|w| u16::from_be_bytes([w[0], w[1]]))
        .collect())
}

/// What the server reads of a ClientHello (RFC 5246 7.4.1.2).
#[derive(Debug, Default)]
struct ClientHello {
    version: u16,
    random: [u8; 32],
    suites: Vec<u16>,
    compression: Vec<u8>,
    sni: Option<String>,
    groups: Option<Vec<u16>>,
    point_formats: Option<Vec<u8>>,
    signature_algorithms: Option<Vec<u16>>,
    extended_master_secret: bool,
    renegotiation_info: Option<Vec<u8>>,
    /// The `max_fragment_length` code, 1 to 4, for 2^9 to 2^12 (RFC 6066 4).
    max_fragment_length: Option<u8>,
}

impl ClientHello {
    fn parse(body: &[u8]) -> Result<ClientHello, Fatal> {
        let mut r = Reader { bytes: body };
        let mut hello = ClientHello {
            version: r.u16()?,
            random: r.take(32)?.try_into().expect("32 bytes"),
            ..ClientHello::default()
        };
        let session_id = r.vec(1)?;
        if session_id.len() > 32 {
            return Err(TlsAlert::DECODE_ERROR);
        }
        hello.suites = u16_list(r.vec(2)?)?;
        hello.compression = r.vec(1)?.to_vec();
        if hello.compression.is_empty() {
            return Err(TlsAlert::DECODE_ERROR);
        }
        // Extensions may be absent altogether (RFC 5246 7.4.1.2).
        if r.is_empty() {
            return Ok(hello);
        }
        let mut exts = Reader { bytes: r.vec(2)? };
        r.done()?;
        let mut seen = Vec::new();
        while !exts.is_empty() {
            let kind = exts.u16()?;
            let data = exts.vec(2)?;
            // No extension may appear twice (RFC 5246 7.4.1.4).
            if seen.contains(&kind) {
                return Err(TlsAlert::ILLEGAL_PARAMETER);
            }
            seen.push(kind);
            let mut d = Reader { bytes: data };
            match kind {
                EXT_SERVER_NAME => {
                    let mut list = Reader { bytes: d.vec(2)? };
                    d.done()?;
                    if list.is_empty() {
                        return Err(TlsAlert::DECODE_ERROR);
                    }
                    while !list.is_empty() {
                        let name_type = list.u8()?;
                        let name = list.vec(2)?;
                        if name_type == 0 && hello.sni.is_none() {
                            if name.is_empty() {
                                return Err(TlsAlert::DECODE_ERROR);
                            }
                            hello.sni = Some(String::from_utf8_lossy(name).to_ascii_lowercase());
                        }
                    }
                }
                EXT_MAX_FRAGMENT_LENGTH => {
                    let code = d.u8()?;
                    d.done()?;
                    if !(1..=4).contains(&code) {
                        return Err(TlsAlert::ILLEGAL_PARAMETER);
                    }
                    hello.max_fragment_length = Some(code);
                }
                EXT_SUPPORTED_GROUPS => {
                    hello.groups = Some(u16_list(d.vec(2)?)?);
                    d.done()?;
                }
                EXT_EC_POINT_FORMATS => {
                    let formats = d.vec(1)?;
                    d.done()?;
                    if formats.is_empty() {
                        return Err(TlsAlert::DECODE_ERROR);
                    }
                    hello.point_formats = Some(formats.to_vec());
                }
                EXT_SIGNATURE_ALGORITHMS => {
                    hello.signature_algorithms = Some(u16_list(d.vec(2)?)?);
                    d.done()?;
                }
                EXT_EXTENDED_MASTER_SECRET => {
                    // Its body is empty (RFC 7627 5.1).
                    d.done()?;
                    hello.extended_master_secret = true;
                }
                EXT_RENEGOTIATION_INFO => {
                    hello.renegotiation_info = Some(d.vec(1)?.to_vec());
                    d.done()?;
                }
                // session_ticket, encrypt_then_mac and the rest are not answered.
                _ => {}
            }
        }
        Ok(hello)
    }
}
