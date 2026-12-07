//! The air between radio stations, which the engine owns. The stations are each active core
//! with a radio, in slot order, then the network. A frame lands at its end, and the air gives
//! it to every other station tuned to its channel there, ORs their answers and hands the `Ack`
//! to its sender before the sender runs on. `docs/engine/engine.md`, The air, holds the rules.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbe_model::air::{Ack, AirFrame, Channel, Signal};
use orbe_model::{Stop, Time};
use orbe_net::{Network, Row};

use crate::active::{Chip, Core};

/// How every station hears every other. The air models no distance and no fading.
pub(crate) const SIGNAL: Signal = Signal {
    rssi_dbm: -50,
    noise_dbm: -95,
};

/// The signal a netlist's `rssi_dbm` may set, in dBm.
pub(crate) const RSSI_DBM: std::ops::RangeInclusive<i8> = -100..=-20;

/// The netlist network's state at t = 0 beside its `Config`: whether the access point is up,
/// and the signal each station hears from it and it from each station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) up: bool,
    pub(crate) rssi_dbm: i8,
}

impl Default for Link {
    fn default() -> Link {
        Link {
            up: true,
            rssi_dbm: SIGNAL.rssi_dbm,
        }
    }
}

/// The network as an active core with no part: no pins, no drives, and its frames on the air.
/// `Clone` is the checkpoint, and its scene data sits behind an `Arc` every copy shares.
#[derive(Clone, Debug)]
pub(crate) struct Net {
    network: Network,
    /// The frame that ended at its last stop, until the landing there hands it on.
    aired: Option<AirFrame>,
    /// The rows it made, in order, until a delivery stages them.
    rows: Vec<Row>,
    /// How each station hears it, and it hears each station.
    signal: Signal,
    /// Each address a chip sent a management or data frame from that it heard, with that
    /// chip's slot, or `None` once two chips have sent from it. A sketch may give its radio
    /// another MAC than its eFuses hold, so this is what names a station's chip. Each step
    /// copies the core, and these change only on the few frames that teach it something, so
    /// a copy shares them.
    senders: Arc<BTreeMap<[u8; 6], Option<usize>>>,
    /// The address each chip's slot sent its latest heard frame from.
    latest: Arc<BTreeMap<usize, [u8; 6]>>,
}

impl Net {
    pub(crate) fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let stop = self.network.run_until(limit);
        if stop.is_some_and(|stop| stop.record) {
            debug_assert!(self.aired.is_none(), "a landing hands on each frame");
            self.network.take_aired(|frame| self.aired = Some(frame));
        }
        self.take_rows();
        stop
    }

    pub(crate) fn tuned(&self) -> Option<Channel> {
        self.network.tuned()
    }

    pub(crate) fn aired(&self) -> Option<&AirFrame> {
        self.aired.as_ref()
    }

    pub(crate) fn drop_aired(&mut self) {
        self.aired = None;
    }

    pub(crate) fn hear(&mut self, at: Time, frame: &AirFrame, signal: Signal) -> Ack {
        let ack = self.network.hear(at, frame, signal);
        self.take_rows();
        ack
    }

    /// Keeps the transmitter address of `frame`, which the chip in `slot` sent and it heard,
    /// as that chip's. A control frame names no transmitter here and is skipped.
    pub(crate) fn heard_from(&mut self, frame: &AirFrame, slot: usize) {
        let Some(ta) = transmitter(&frame.mpdu) else {
            return;
        };
        match self.senders.get(&ta) {
            Some(Some(sender)) if *sender != slot => {
                Arc::make_mut(&mut self.senders).insert(ta, None);
            }
            Some(_) => {}
            None => {
                Arc::make_mut(&mut self.senders).insert(ta, Some(slot));
            }
        }
        if self.latest.get(&slot) != Some(&ta) {
            Arc::make_mut(&mut self.latest).insert(slot, ta);
        }
    }

    /// The address the chip in each slot sent its latest heard frame from.
    pub(crate) fn latest(&self) -> &BTreeMap<usize, [u8; 6]> {
        &self.latest
    }

    /// Each address a chip sent from that it heard, with that chip's slot, or `None` for an
    /// address two chips sent from.
    pub(crate) fn senders(&self) -> &BTreeMap<[u8; 6], Option<usize>> {
        &self.senders
    }

    pub(crate) fn acked(&mut self, at: Time, ack: Ack) {
        self.network.acked(at, ack);
        self.take_rows();
    }

    #[cfg(test)]
    pub(crate) fn send_msdu(
        &mut self,
        at: Time,
        sta: orbe_net::Mac,
        msdu: &[u8],
    ) -> Result<(), orbe_net::PastEvent> {
        self.network.send_msdu(at, sta, msdu)
    }

    pub(crate) fn with_network<R>(&mut self, f: impl FnOnce(&mut Network) -> R) -> R {
        let out = f(&mut self.network);
        self.take_rows();
        out
    }

    pub(crate) fn network(&self) -> &Network {
        &self.network
    }

    /// How each station hears it, and it hears each station.
    pub(crate) fn signal(&self) -> Signal {
        self.signal
    }

    pub(crate) fn set_signal(&mut self, rssi_dbm: i8) {
        self.signal.rssi_dbm = rssi_dbm;
    }

    /// Hands over and drops each row it made at or before `through`, in order.
    pub(crate) fn drain_rows(&mut self, through: Time, made: impl FnMut(Row)) {
        let ended = self.rows.partition_point(|row| row.at <= through);
        self.rows.drain(..ended).for_each(made);
    }

    fn take_rows(&mut self) {
        let rows = &mut self.rows;
        self.network.take_rows(|row| {
            debug_assert!(rows.last().is_none_or(|last| last.at <= row.at));
            rows.push(row);
        });
    }
}

/// The transmitter address of a management or data MPDU, its second address (IEEE 802.11-2020,
/// 9.2.3 and 9.3.3.2: frame control, duration, address 1, then address 2 at byte 10). A
/// control frame, type 1, has none there for every subtype, and `None`.
fn transmitter(mpdu: &[u8]) -> Option<[u8; 6]> {
    let kind = mpdu.first()? >> 2 & 0b11;
    if kind != 0 && kind != 2 {
        return None;
    }
    mpdu.get(10..16)?.try_into().ok()
}

/// The active chip of the netlist's `network`. An access point down at t = 0 is taken down
/// there, before anything runs.
pub(crate) fn chip(config: &orbe_net::Config, link: Link) -> Chip {
    let mut net = Net {
        network: Network::new(config.clone()),
        aired: None,
        rows: Vec::new(),
        signal: Signal {
            rssi_dbm: link.rssi_dbm,
            ..SIGNAL
        },
        senders: Arc::default(),
        latest: Arc::default(),
    };
    if !link.up {
        net.with_network(|network| network.set_up(Time::ZERO, false));
    }
    Chip {
        part: None,
        outputs: Vec::new(),
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Default::default(),
        core: Core::Net(Box::new(net)),
    }
}

/// The stations, by slot: each core with a radio in slot order, then the network.
pub(crate) struct Air {
    stations: Vec<usize>,
    /// Each frame a landing handed on, with its sender's slot, in landing order. A landing run
    /// again after a rewind logs its frames again.
    #[cfg(test)]
    pub(crate) log: Vec<(usize, AirFrame)>,
    /// The frames whose sender hears no ACK, though a station took them, as if the ACK were
    /// lost on the air. It reads only the frame, so a landing run again loses the same ones.
    #[cfg(test)]
    pub(crate) lose_ack: Option<fn(&AirFrame) -> bool>,
}

impl Air {
    /// `None` without the network, as in a netlist without `network`.
    pub(crate) fn new(cores: &[Core]) -> Option<Air> {
        let net = |core: &Core| matches!(core, Core::Net(_));
        if !cores.iter().any(net) {
            return None;
        }
        let slots = || cores.iter().enumerate();
        let radios = slots().filter(|(_, core)| core.radio() && !net(core));
        let nets = slots().filter(|(_, core)| net(core));
        let stations = radios.chain(nets).map(|(slot, _)| slot).collect();
        Some(Air {
            stations,
            #[cfg(test)]
            log: Vec::new(),
            #[cfg(test)]
            lose_ack: None,
        })
    }

    /// The slot of each station, in station order.
    pub(crate) fn stations(&self) -> &[usize] {
        &self.stations
    }

    pub(crate) fn is_station(&self, slot: usize) -> bool {
        self.stations.contains(&slot)
    }
}
