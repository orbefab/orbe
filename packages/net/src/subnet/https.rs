//! HTTPS on port 443: the TLS 1.2 server with the HTTP/1.1 responder inside it.

use orbe_model::Time;

use crate::http::{HttpConn, HttpOutput, HttpRecord, HttpScheme, HttpTable};
use crate::tls::TlsAlert;
use crate::tls::server::{TlsCtx, TlsOut, TlsServer};
use crate::{Event, Mac};

/// How long a handshake may take from accept, 60 s, the same bound as an HTTP request. A
/// connection still in its handshake then closes with no alert.
pub const HANDSHAKE_TIMEOUT_PS: u64 = 60 * 1_000_000_000_000;

/// What one call gave the connection's caller.
#[derive(Default)]
pub(crate) struct HttpsOutput {
    pub(crate) bytes: Vec<u8>,
    pub(crate) records: Vec<HttpRecord>,
    pub(crate) events: Vec<Event>,
    pub(crate) close: bool,
}

/// One HTTPS connection: its TLS state and, once the handshake is done, its HTTP state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HttpsConn {
    sta: Mac,
    tls: TlsServer,
    http: HttpConn,
    /// When a handshake still going gives up.
    handshake_deadline: Option<Time>,
    closing: bool,
}

impl HttpsConn {
    pub(crate) fn new(sta: Mac, at: Time, counter: u64) -> HttpsConn {
        HttpsConn {
            sta,
            tls: TlsServer::new(counter),
            http: HttpConn::new(sta, HttpScheme::Https, at),
            handshake_deadline: at
                .as_ps()
                .checked_add(HANDSHAKE_TIMEOUT_PS)
                .map(Time::from_ps),
            closing: false,
        }
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing
    }

    pub(crate) fn deadline(&self) -> Option<Time> {
        if self.closing {
            None
        } else if self.tls.is_open() {
            self.http.deadline()
        } else {
            self.handshake_deadline
        }
    }

    /// Takes bytes from the stream.
    pub(crate) fn feed(
        &mut self,
        at: Time,
        ctx: &TlsCtx<'_>,
        table: &HttpTable,
        incoming: &[u8],
    ) -> HttpsOutput {
        let mut out = HttpsOutput::default();
        if self.closing {
            return out;
        }
        let mut tls = TlsOut::default();
        let was_open = self.tls.is_open();
        self.tls.feed(ctx, incoming, &mut tls);
        if !was_open && self.tls.is_open() {
            // The request timer starts when the handshake ends.
            self.http = HttpConn::new(self.sta, HttpScheme::Https, at);
        }
        if !tls.app.is_empty() {
            let http = self.http.feed(at, table, &tls.app);
            self.answer(http, &mut tls, &mut out);
        }
        if tls.peer_closed && !self.closing {
            let http = self.http.on_eof();
            self.answer(http, &mut tls, &mut out);
            self.tls.close_notify(&mut tls);
            tls.close = true;
        }
        self.finish(tls, &mut out);
        out
    }

    /// The client closed its side of the stream, with or without `close_notify`.
    pub(crate) fn on_eof(&mut self) -> HttpsOutput {
        let mut out = HttpsOutput::default();
        if self.closing {
            return out;
        }
        let mut tls = TlsOut::default();
        if self.tls.is_open() {
            let http = self.http.on_eof();
            self.answer(http, &mut tls, &mut out);
            self.tls.close_notify(&mut tls);
        }
        tls.close = true;
        self.finish(tls, &mut out);
        out
    }

    /// The handshake or the HTTP timer ran out.
    pub(crate) fn on_timeout(&mut self) -> HttpsOutput {
        let mut out = HttpsOutput::default();
        if self.closing {
            return out;
        }
        let mut tls = TlsOut::default();
        if self.tls.is_open() {
            let http = self.http.on_timeout();
            self.answer(http, &mut tls, &mut out);
        } else {
            tls.close = true;
        }
        self.finish(tls, &mut out);
        out
    }

    /// Seals the responder's bytes, and ends with `close_notify` when it closes.
    fn answer(&mut self, http: HttpOutput, tls: &mut TlsOut, out: &mut HttpsOutput) {
        self.tls.send_app(&http.bytes, &mut tls.bytes);
        out.records.extend(http.records);
        out.events.extend(http.events);
        if http.close {
            self.tls.close_notify(tls);
            tls.close = true;
        }
    }

    fn finish(&mut self, tls: TlsOut, out: &mut HttpsOutput) {
        let host = self.tls.sni().unwrap_or("").to_string();
        for (by, level, alert) in tls.alerts {
            // A close_notify is how a connection ends, so it makes no row.
            if alert == TlsAlert::CLOSE_NOTIFY {
                continue;
            }
            out.events.push(Event::TlsAlert {
                sta: self.sta,
                host: host.clone(),
                by,
                level,
                alert,
            });
        }
        out.bytes.extend(tls.bytes);
        if tls.close || self.tls.is_closed() {
            out.close = true;
            self.closing = true;
        }
    }
}
