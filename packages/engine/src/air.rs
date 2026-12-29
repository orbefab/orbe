//! The air between radio stations, which the engine owns. The stations are each active core
//! with a radio, in slot order, then the network. A frame lands at its end, and the air gives
//! it to every other station tuned to its channel there, ORs their answers and hands the `Ack`
//! to its sender before the sender runs on. `docs/engine/engine.md`, The air, holds the rules.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbe_model::air::{Ack, AirFrame, Channel, Signal};
use orbe_model::{Stop, Time};
use orbe_net::{Event, Joined, Network, Row};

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
    rows: Vec<HeldRow>,
    /// How each station hears it, and it hears each station.
    signal: Signal,
    /// Which radio holds each station address. Each step copies the core, and this changes
    /// only on a join, so a copy shares it.
    holders: Arc<Holders>,
    /// Each MQTT client by its station address and client identifier, with the slot of the
    /// station whose radio sent the CONNECT the broker accepted. It changes only on a CONNECT,
    /// so a copy shares it.
    opened: Arc<BTreeMap<([u8; 6], String), usize>>,
}

/// Which radio holds each station address, and the address each radio last joined on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Holders {
    /// Each station address the access point accepted an authentication or an association
    /// on, with the slot of the station whose radio sent the latest one. The access point
    /// sees one station per address, so a second radio that joins on an address takes it
    /// over, as on a real network.
    by_sta: BTreeMap<[u8; 6], usize>,
    /// The slot of each station that joined, with the address it last joined on.
    latest: BTreeMap<usize, [u8; 6]>,
}

impl Holders {
    /// The slot of the station that holds station address `sta`, when one joined on it.
    pub(crate) fn holder(&self, sta: [u8; 6]) -> Option<usize> {
        self.by_sta.get(&sta).copied()
    }

    /// The address the station in `slot` last joined on, while it still holds it.
    pub(crate) fn held(&self, slot: usize) -> Option<[u8; 6]> {
        let sta = *self.latest.get(&slot)?;
        (self.holder(sta) == Some(slot)).then_some(sta)
    }
}

/// A row the network made, with the slot of the station that held the row's station address
/// when it made the row, and the network as the row left it. `holder` is `None` for a row that
/// names no station, or an address no station has joined on.
#[derive(Clone, Debug)]
pub(crate) struct HeldRow {
    pub(crate) row: Row,
    pub(crate) holder: Option<usize>,
    /// The stations joined once the network made the row.
    pub(crate) joined: Arc<Joined>,
    /// Which radio held each station address once the network made the row.
    pub(crate) holders: Arc<Holders>,
}

impl Net {
    pub(crate) fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let stop = self.network.run_until(limit);
        if stop.is_some_and(|stop| stop.record) {
            debug_assert!(self.aired.is_none(), "a landing hands on each frame");
            self.network.take_aired(|frame| self.aired = Some(frame));
        }
        self.take_rows(None);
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

    /// Hears `frame`, which the station in slot `sender` sent. An authentication or an
    /// association the access point accepts from it makes that station the holder of the
    /// frame's address.
    pub(crate) fn hear(
        &mut self,
        at: Time,
        frame: &AirFrame,
        signal: Signal,
        sender: usize,
    ) -> Ack {
        let ack = self.network.hear(at, frame, signal);
        self.take_rows(Some(sender));
        ack
    }

    /// The slot of the station whose radio opened the MQTT client `client_id` on station
    /// address `sta`.
    pub(crate) fn opener(&self, sta: [u8; 6], client_id: &str) -> Option<usize> {
        self.opened.get(&(sta, client_id.to_string())).copied()
    }

    pub(crate) fn acked(&mut self, at: Time, ack: Ack) {
        self.network.acked(at, ack);
        self.take_rows(None);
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
        self.take_rows(None);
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
    pub(crate) fn drain_rows(&mut self, through: Time, made: impl FnMut(HeldRow)) {
        let ended = self.rows.partition_point(|held| held.row.at <= through);
        self.rows.drain(..ended).for_each(made);
    }

    /// Takes the network's new rows, each with its station's holder. `sender` is the slot of
    /// the station whose frame the network just heard, which holds each address the access
    /// point accepted it on, and opens each MQTT client the broker accepted from it.
    fn take_rows(&mut self, sender: Option<usize>) {
        let (rows, holders, opened) = (&mut self.rows, &mut self.holders, &mut self.opened);
        self.network.take_joined_rows(|row, joined| {
            debug_assert!(rows.last().is_none_or(|last| last.row.at <= row.at));
            let sta = row.event.sta().map(|sta| sta.0);
            if let (Some(sender), Some(sta), true) = (sender, sta, accepted(&row.event))
                && (holders.holder(sta) != Some(sender)
                    || holders.latest.get(&sender) != Some(&sta))
            {
                let holders = Arc::make_mut(holders);
                holders.by_sta.insert(sta, sender);
                holders.latest.insert(sender, sta);
            }
            let holder = sta.and_then(|sta| holders.holder(sta));
            if let Event::MqttConn { sta, client_id } = &row.event
                && let Some(opener) = sender.or(holder)
                && opened.get(&(sta.0, client_id.clone())) != Some(&opener)
            {
                Arc::make_mut(opened).insert((sta.0, client_id.clone()), opener);
            }
            rows.push(HeldRow {
                row,
                holder,
                joined,
                holders: Arc::clone(holders),
            });
        });
    }
}

/// Whether `event` is the access point accepting a station's authentication or association,
/// status 0, Successful (IEEE 802.11-2020, Table 9-50).
fn accepted(event: &Event) -> bool {
    matches!(
        event,
        Event::Auth { status: 0, .. } | Event::Assoc { status: 0, .. }
    )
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
        holders: Arc::default(),
        opened: Arc::default(),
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
#[derive(Clone)]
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
