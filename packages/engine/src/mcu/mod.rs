//! The table of microcontroller kinds. Each chip crate runs its chip on the `orbe-mcu`
//! contract, and the engine keeps what the circuit sees: each kind's netlist part and the
//! outputs, watches and samples it builds from it, the net each output sits on, and the records
//! a chip sent until a commit stages them. [docs/engine/mcu.md](../../../../docs/engine/mcu.md)
//! says what a chip implements.
//!
//! [`Mcu`] holds one chip of any kind in the table. Its calls dispatch with a `match` on the
//! kind, so no call on a chip goes through a `dyn`.

pub(crate) mod atmega328p;
pub(crate) mod esp32;
pub(crate) mod esp32s3;
pub(crate) mod espressif;
mod extremes;
pub(crate) mod i2c_records;
mod report;

use std::sync::Arc;

use orbe_mcu::{Frame, Mcu as _, Note, Phase, Place, Sent, SentKind};
use orbe_model::air::{Ack, AirFrame, Channel, Signal as Heard};
use orbe_model::{Drive, Readings, Stop, Time};

use crate::active::{Chip, Output, Stage, Takes};
use crate::link::{Record, RecordKind, SpiNets, SpiPinNames};
use crate::mna::Node;
use crate::netlist::{NetId, PartId, Threshold};
use crate::output_stage::OutputStage;
use crate::watch::{Guaranteed, Signal, Watch};

pub use atmega328p::{Atmega328p, Atmega328pRatings, Bootloader, Firmware, Fuses, Start};
pub use esp32::{Esp32, Esp32Firmware};
pub use esp32s3::{Esp32s3, Esp32s3Firmware};
pub(crate) use espressif::delayed_reset;
pub(crate) use report::{fault, note, symbolize};

/// The chip `image` was built for and the chip a part of `kind` has, when they are two. An ESP-IDF
/// image names its chip in its header, and any other file says nothing.
pub fn other_chip(kind: &str, image: &[u8]) -> Option<(&'static str, &'static str)> {
    let has = match kind {
        "esp32" => "ESP32",
        "esp32s3" => "ESP32-S3",
        _ => return None,
    };
    let built_for = orbe_espressif::built_for(image)?;
    (built_for != has).then_some((built_for, has))
}

/// A chip, and the net of each of its outputs, the records it sent that it still holds and the
/// frame it put on the air that ended at its last stop.
#[derive(Debug)]
pub(crate) struct Host<M> {
    pub(crate) mcu: M,
    /// Shared with every copy, so a copy copies a pointer.
    nets: Arc<[NetId]>,
    /// The pin name of each output, in the same order as `nets`.
    pins: Arc<[&'static str]>,
    /// In the order it sent them.
    records: Vec<Record>,
    /// How many records it has made.
    made: u64,
    /// The frame that ended at its last stop, until the landing there hands it on.
    aired: Option<AirFrame>,
    /// Picoseconds its supply's conductance takes to move to a new load, or 0 when it steps.
    ramp: u64,
    /// The load in force since its last change.
    load: u8,
    /// Each change of its load that ended less than `ramp` before the latest one, oldest
    /// first. Empty while it steps.
    changes: Vec<LoadChange>,
    /// What its supply draws for the lines it holds as records, as [`Host::settle_held`] set
    /// it. `None` on a chip that draws for no held line.
    held: Option<Held>,
    /// The share of the time up to the chip's next stop that `SCL` and `SDA` of its I2C bus of
    /// records would be low on their edges, as [`crate::active::Actives::land`] set it.
    lows: [f64; 2],
    /// A spare copy of the chip, which [`Host::settle_held`] runs ahead, kept so each look reuses
    /// its buffers. It holds nothing of the run, so a copy of the host does not copy it.
    peek: Option<Box<M>>,
}

/// What a chip's supply draws for the lines it holds as records, from the commit at the stop
/// where [`Host::settle_held`] last set it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    /// The share of each held line its supply draws for.
    pub(crate) shares: [f64; 2],
    /// The time the share was found up to: the stop the copy found, the end of its look, or the
    /// commit itself while the chip idles. The draw holds up to the chip's first stop at or
    /// after it.
    pub(crate) end: Time,
    /// The time of the chip's last stop.
    pub(crate) stopped: Time,
}

impl Held {
    /// Nothing drawn, up to its first stop.
    pub(crate) fn idle() -> Self {
        Self {
            shares: [0.0; 2],
            end: Time::ZERO,
            stopped: Time::ZERO,
        }
    }
}

/// A change of the load a chip reports, at the stop where it took effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LoadChange {
    pub(crate) at: Time,
    pub(crate) from: u8,
    pub(crate) to: u8,
}

/// When a line of an I2C bus of records would be low on its edges, as
/// [`orbe_mcu::Mcu::i2c_low_spans`] gives it.
pub(crate) type LowSpans = Vec<(Time, Time)>;

/// How many ps from `from` to `to` a line that is low in `spans` is low.
pub(crate) fn low_ps(spans: &[(Time, Time)], from: Time, to: Time) -> u64 {
    let within = |&(start, end): &(Time, Time)| {
        (end.min(to).as_ps()).saturating_sub(start.max(from).as_ps())
    };
    spans.iter().map(within).sum()
}

impl<M: Clone> Clone for Host<M> {
    fn clone(&self) -> Self {
        Host {
            mcu: self.mcu.clone(),
            nets: Arc::clone(&self.nets),
            pins: Arc::clone(&self.pins),
            records: self.records.clone(),
            made: self.made,
            aired: self.aired.clone(),
            ramp: self.ramp,
            load: self.load,
            changes: self.changes.clone(),
            held: self.held,
            lows: self.lows,
            peek: None,
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.mcu.clone_from(&source.mcu);
        if !Arc::ptr_eq(&self.nets, &source.nets) {
            self.nets = Arc::clone(&source.nets);
        }
        if !Arc::ptr_eq(&self.pins, &source.pins) {
            self.pins = Arc::clone(&source.pins);
        }
        self.records.clone_from(&source.records);
        self.made = source.made;
        self.aired.clone_from(&source.aired);
        self.ramp = source.ramp;
        self.load = source.load;
        self.changes.clone_from(&source.changes);
        self.held = source.held;
        self.lows = source.lows;
    }
}

impl<M: orbe_mcu::Mcu> Host<M> {
    /// Whether `self` and `other`, one chip run from one state to one limit in different calls,
    /// hold the same run, as [`orbe_mcu::Mcu::same_run`] says of their chips.
    #[cfg(debug_assertions)]
    fn same_run(&self, other: &Self) -> bool {
        let rest = |host: &Self| {
            let Host {
                mcu: _,
                nets,
                pins,
                records,
                made,
                aired,
                ramp,
                load,
                changes,
                held,
                lows,
                peek: _,
            } = host;
            orbe_mcu::digest(&(
                nets, pins, records, made, aired, ramp, load, changes, held, lows,
            ))
        };
        self.mcu.same_run(&other.mcu) && rest(self) == rest(other)
    }

    /// Takes what the chip sent at a stop with `record` set, as records on its outputs' nets, and
    /// the frame it put on the air that ended there.
    #[inline]
    fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let stop = self.mcu.run_until(limit)?;
        if M::SENDS && stop.record {
            let Host {
                mcu,
                nets,
                pins,
                records,
                made,
                ..
            } = self;
            mcu.take_sent(|sent| {
                records.push(record(nets, pins, sent, *made));
                *made += 1;
            });
        }
        if stop.record {
            debug_assert!(self.aired.is_none(), "a landing hands on each frame");
            let aired = &mut self.aired;
            self.mcu.take_aired(|frame| *aired = Some(frame));
        }
        if self.ramp > 0 {
            self.note_load(stop.at);
        }
        if let Some(held) = &mut self.held {
            held.stopped = stop.at;
        }
        Some(stop)
    }

    /// At a commit at `at`, where it reached, lets the chip drop the shares it kept for times
    /// before `at`. At the chip's first stop at or after the end of the stretch set last, it sets
    /// `held` to the mean share of each held line from `at` to the stop a copy run on to `until`
    /// finds, or to `until`. A commit anywhere else keeps the draw, so where a run is split never
    /// moves it. A stretch with no byte before a stop joins the stretch after it, up to the next
    /// stop, when it is at most four times as long, as the gap between two bursts of one frame
    /// is, so the supply does not step from nothing at each burst. A copy that finds no stop and
    /// no byte by `until` leaves the chip idle, drawing nothing up to its next stop, so the copy
    /// never runs through a sketch's wait between frames. While its lines run as no records, as
    /// with `SPE` clear, it draws nothing held and looks no further, up to its next stop. So a
    /// first burst after they start to run, with no stop between, draws nothing until then.
    fn settle_held(&mut self, at: Time, until: Time) {
        let Some(held) = self.held else {
            return;
        };
        self.mcu.forget_held_shares(at);
        let stopped = held.stopped;
        if at < held.end || at != stopped {
            return;
        }
        let settled = |shares, end| {
            Some(Held {
                shares,
                end,
                stopped,
            })
        };
        if !self.mcu.runs_held() && self.mcu.held_shares(at, at) == [0.0; 2] {
            self.held = settled([0.0; 2], at);
            return;
        }
        let mcu = &self.mcu;
        let peek = self.peek.get_or_insert_with(|| Box::new(mcu.clone()));
        M::clone_from(peek, mcu);
        let stop = peek.run_until(until);
        let first = stop.map_or(until, |stop| stop.at);
        let mut shares = peek.held_shares(at, first);
        if stop.is_none() && shares == [0.0; 2] {
            self.held = settled(shares, at);
            return;
        }
        let mut end = first;
        // A stretch with no byte looks one stop further, so a bus whose bytes go on their edges
        // looks no further than the next edge but one. A copy stopped for a sample waits for its
        // volts, so it looks no further.
        if shares == [0.0; 2]
            && let Some(Stop { sample: false, .. }) = stop
        {
            let next = peek.run_until(until).map_or(until, |stop| stop.at);
            let joined = peek.held_shares(at, next);
            if joined != [0.0; 2]
                && first.as_ps() - at.as_ps() <= (next.as_ps() - first.as_ps()) * 4
            {
                (shares, end) = (joined, next);
            }
        }
        self.held = settled(shares, end);
    }

    /// Keeps a change of its load at `at`, a stop, and drops each change whose ramp ended by
    /// then. The contract changes the load only at a stop.
    fn note_load(&mut self, at: Time) {
        let load = self.mcu.load();
        if load == self.load {
            return;
        }
        let ramp = self.ramp;
        self.changes
            .retain(|change| change.at.as_ps().saturating_add(ramp) > at.as_ps());
        self.changes.push(LoadChange {
            at,
            from: self.load,
            to: load,
        });
        self.load = load;
    }

    fn sample(&mut self, world: &crate::world::World, at: Time, volts: &[f64]) {
        let readings = M::WORLD.iter().fold(Readings::NONE, |readings, &quantity| {
            match world.before(quantity, at) {
                Some(value) => readings.with(quantity, value),
                None => readings,
            }
        });
        self.mcu.sample(at, volts, &readings);
    }

    fn drain_records(&mut self, through: Time, sent: impl FnMut(Record)) {
        let ended = self.records.partition_point(|record| record.end <= through);
        self.records.drain(..ended).for_each(sent);
    }

    fn in_flight(&self, ahead: &Self, at: Time) -> Vec<Record> {
        self.mcu
            .in_flight(&ahead.mcu, at)
            .into_iter()
            .map(|sent| record(&self.nets, &self.pins, sent, 0))
            .collect()
    }
}

/// `sent` as the `seq`th record of its chip, on the nets of the outputs it went out on.
fn record(nets: &[NetId], output_pins: &[&'static str], sent: Sent, seq: u64) -> Record {
    let net = |output: Option<usize>| output.map(|k| nets[k]);
    let pin = |output: Option<usize>| output.map(|k| output_pins[k]);
    Record {
        seq,
        start: sent.start,
        end: sent.end,
        peripheral: sent.peripheral,
        pin: sent.pin,
        kind: match sent.kind {
            SentKind::Spi { spi, pins, bang } => RecordKind::Spi {
                spi,
                bang,
                nets: SpiNets {
                    cs: net(pins.cs),
                    sclk: net(pins.sclk),
                    data: pins.data.map(net),
                },
                pins: SpiPinNames {
                    cs: pin(pins.cs),
                    sclk: pin(pins.sclk),
                    data: pins.data.map(pin),
                },
            },
            SentKind::Pulses { pulses, output } => RecordKind::Pulses {
                pulses,
                net: nets[output],
            },
            SentKind::Duty { duty, output } => RecordKind::Duty {
                duty,
                net: nets[output],
            },
            SentKind::I2c { i2c, scl, sda } => RecordKind::I2c {
                i2c,
                scl: nets[scl],
                sda: nets[sda],
                sda_pin: output_pins[sda],
                answer: None,
            },
        },
    }
}

/// A chip's pads as its part wires them: what every pad shares, and each pad.
pub(crate) struct Pads<'a> {
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    pub(crate) output: &'a OutputStage,
    /// Ohm. Every pad's to `vcc` and again to `gnd`, in every drive state.
    pub(crate) leakage: f64,
    /// Volt. The supply, `V(vcc) - V(gnd)`, at or below which the chip is off: its own
    /// power-down point, under which it is held whatever its pins read. Every pad reads low
    /// there.
    pub(crate) off: f64,
    pub(crate) pads: Vec<Pad<'a>>,
}

/// One pad with a net.
pub(crate) struct Pad<'a> {
    pub(crate) net: NetId,
    /// The stage it drives through where it is not every pad's.
    pub(crate) stage: Option<&'a OutputStage>,
    /// Ohm. `None` on a pad that never pulls up.
    pub(crate) pull_up: Option<f64>,
    /// Ohm. Alternate strong pull-up when the core asserts `strong_pull_up`, `None` when none.
    pub(crate) strong_pull_up: Option<f64>,
    /// Ohm. `None` on a pad that never pulls down.
    pub(crate) pull_down: Option<f64>,
    /// The fractions of its supply it reads a level at.
    pub(crate) threshold: &'a Threshold,
}

impl Pads<'_> {
    /// One output and one watch per pad, in its order. A pad drives through the output stage
    /// from `vcc` and into `gnd`, and reads high above `threshold.high` of its supply and low
    /// below `threshold.low`, while the supply is above `off`.
    pub(crate) fn build(&self) -> (Vec<Output>, Vec<Watch>) {
        let stage = |drop: &crate::netlist::Value, resistance: &crate::netlist::Value| Stage {
            drop: drop.si.get(),
            resistance: resistance.si.get(),
        };
        let outputs = self
            .pads
            .iter()
            .map(|pad| {
                let output = pad.stage.unwrap_or(self.output);
                Output {
                    pin: pad.net,
                    vcc: self.vcc,
                    gnd: self.gnd,
                    high: stage(&output.high_drop, &output.high_resistance),
                    low: stage(&output.low_drop, &output.low_resistance),
                    pull_up: pad.pull_up,
                    strong_pull_up: pad.strong_pull_up,
                    pull_down: pad.pull_down,
                    leakage: Some(self.leakage),
                }
            })
            .collect();
        let watches = self
            .pads
            .iter()
            .map(|pad| self.input(pad.net, pad.threshold))
            .collect();
        (outputs, watches)
    }

    /// The watch of an input on `net` that reads high above `threshold.high` of the supply and
    /// low below `threshold.low`, while the supply is above `off`, and low at or below it.
    pub(crate) fn input(&self, net: NetId, threshold: &Threshold) -> Watch {
        // V(net) - f * V(VCC) - (1 - f) * V(GND): the input against a fraction of its own supply.
        let against = |fraction: f64| Signal {
            terms: vec![
                (Node::from(net), 1.0),
                (Node::from(self.vcc), -fraction),
                (Node::from(self.gnd), fraction - 1.0),
            ],
            offset: 0.0,
        };
        // V(VCC) - V(GND) - off. A chip with no supply reads nothing, so its inputs read low.
        // Against fractions of a supply at or near 0 V the band closes to nothing, and an input
        // would read whichever side of a nanovolt rail it was solved on.
        let powered = Signal {
            terms: vec![(Node::from(self.vcc), 1.0), (Node::from(self.gnd), -1.0)],
            offset: self.off,
        };
        Watch {
            rise: against(threshold.rise()),
            fall: against(threshold.fall()),
            gate: Some(vec![powered]),
            guaranteed: Guaranteed::of(threshold, net, |low, high| (against(high), against(low))),
        }
    }
}

/// The active chip of an MCU part: what the circuit reads, from its part, and `mcu` at
/// power-on, whose outputs are `outputs` in order.
pub(crate) fn chip<M: orbe_mcu::Mcu>(
    part: PartId,
    outputs: Vec<Output>,
    output_pins: Vec<&'static str>,
    watches: Vec<Watch>,
    signals: Vec<(&'static str, usize)>,
    samples: Vec<Signal>,
    mcu: M,
) -> Chip
where
    Mcu: From<Host<M>>,
{
    debug_assert_eq!(outputs.len(), output_pins.len());
    let nets = outputs.iter().map(|output| output.pin).collect();
    let load = mcu.load();
    let host = Host {
        mcu,
        nets,
        pins: output_pins.into(),
        records: Vec::new(),
        made: 0,
        aired: None,
        ramp: 0,
        load,
        changes: Vec::new(),
        held: None,
        lows: [0.0; 2],
        peek: None,
    };
    Chip {
        part: Some(part),
        outputs,
        watches,
        signals,
        samples,
        usarts: M::USARTS,
        twi: M::TWI,
        sends: M::SENDS,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: crate::active::Core::Mcu(Mcu::from(host)),
    }
}

/// The table: one row per kind, its variant and its chip crate's type on the contract. The `$`
/// lets the table define `each`, which runs one expression on the chip of whichever kind an
/// `Mcu` holds.
macro_rules! table {
    ($d:tt $($kind:ident($mcu:ty),)*) => {
        /// A chip of one of the table's kinds.
        #[derive(Debug)]
        pub(crate) enum Mcu {
            $($kind(Box<Host<$mcu>>),)*
        }

        $(impl From<Host<$mcu>> for Mcu {
            fn from(host: Host<$mcu>) -> Mcu {
                Mcu::$kind(Box::new(host))
            }
        })*

        impl Clone for Mcu {
            fn clone(&self) -> Self {
                match self {
                    $(Mcu::$kind(host) => Mcu::$kind(host.clone()),)*
                }
            }

            /// Reuses the buffers of a chip of the same kind.
            fn clone_from(&mut self, source: &Self) {
                match (self, source) {
                    $((Mcu::$kind(host), Mcu::$kind(source)) => host.clone_from(source),)*
                    (host, source) => *host = source.clone(),
                }
            }
        }

        impl Mcu {
            /// Whether `self` and `other`, one chip run from one state to one limit in
            /// different calls, hold the same run, as [`orbe_mcu::Mcu::same_run`] says.
            #[cfg(debug_assertions)]
            pub(crate) fn same_run(&self, other: &Mcu) -> bool {
                match (self, other) {
                    $((Mcu::$kind(host), Mcu::$kind(other)) => host.same_run(other),)*
                    _ => false,
                }
            }

            /// The records it started by `at` and has not ended, where the run ends at `at`.
            /// `ahead` is its copy run on from here.
            pub(crate) fn in_flight(&self, ahead: &Mcu, at: Time) -> Vec<Record> {
                match (self, ahead) {
                    $((Mcu::$kind(host), Mcu::$kind(ahead)) => host.in_flight(ahead, at),)*
                    _ => unreachable!("a copy is of its chip's kind"),
                }
            }
        }

        /// `$body` with `$host` bound to the `Host` that `$mcu` holds.
        macro_rules! each {
            ($d mcu:expr, $d host:ident => $d body:expr) => {
                match $d mcu {
                    $(Mcu::$kind($d host) => $d body,)*
                }
            };
        }
    };
}

table! { $
    Atmega328p(orbe_microchip::Bridge),
    Esp32(orbe_espressif::esp32::Bridge),
    Esp32s3(orbe_espressif::s3::Bridge),
}

/// The calls `active::Core` makes, each on the chip's own type.
impl Mcu {
    #[inline]
    pub(crate) fn run_until(&mut self, limit: Time) -> Option<Stop> {
        each!(self, host => host.run_until(limit))
    }

    pub(crate) fn places(&self, saw: impl FnMut(Place)) {
        each!(self, host => host.mcu.places(saw))
    }

    #[inline]
    pub(crate) fn drive(&self) -> &[Drive] {
        each!(self, host => host.mcu.drive())
    }

    #[inline]
    pub(crate) fn pulled_down(&self) -> &[bool] {
        each!(self, host => host.mcu.pulled_down())
    }

    #[inline]
    pub(crate) fn strong_pull_up(&self) -> &[bool] {
        each!(self, host => host.mcu.strong_pull_up())
    }

    #[inline]
    pub(crate) fn weaker(&self) -> &[u8] {
        each!(self, host => host.mcu.weaker())
    }

    /// The most [`Mcu::weaker`] says of any output.
    pub(crate) fn weakest(&self) -> u8 {
        fn of<M: orbe_mcu::Mcu>(_: &M) -> u8 {
            M::WEAKEST
        }
        each!(self, host => of(&host.mcu))
    }

    #[inline]
    pub(crate) fn load(&self) -> u8 {
        each!(self, host => host.mcu.load())
    }

    pub(crate) fn started(&self) -> bool {
        each!(self, host => host.mcu.started())
    }

    pub(crate) fn sampling(&self) -> u32 {
        each!(self, host => host.mcu.sampling())
    }

    pub(crate) fn drove(&self, output: usize) -> bool {
        each!(self, host => host.mcu.drove(output))
    }

    pub(crate) fn drove_since_reset(&self, output: usize) -> bool {
        each!(self, host => host.mcu.drove_since_reset(output))
    }

    #[inline]
    pub(crate) fn held_level(&self) -> [f64; 2] {
        each!(self, host => host.held.map_or([0.0; 2], |held| held.shares))
    }

    pub(crate) fn settle_held(&mut self, at: Time, until: Time) {
        each!(self, host => host.settle_held(at, until))
    }

    /// Whether its supply draws for lines it holds as records.
    pub(crate) fn holds(&self) -> bool {
        each!(self, host => host.held.is_some())
    }

    /// Has its supply draw `shares` until [`Self::let_go`].
    pub(crate) fn hold(&mut self, shares: [f64; 2]) {
        each!(self, host => {
            if let Some(held) = &mut host.held {
                (held.shares, held.end) = (shares, Time::from_ps(u64::MAX));
            }
        })
    }

    /// Ends a [`Self::hold`], so the commit at `at` settles its draw as one at a stop does.
    pub(crate) fn let_go(&mut self, at: Time) {
        each!(self, host => {
            if let Some(held) = &mut host.held {
                (held.end, held.stopped) = (at, at);
            }
        })
    }

    /// Whether a commit at `at` keeps what its supply draws for the lines it holds: it draws for
    /// none, [`Self::hold`] set the draw, or its lines run as no records.
    pub(crate) fn keeps_held(&self, at: Time) -> bool {
        each!(self, host => host.held.is_none_or(|held| {
            at < held.end || held.shares == [0.0; 2] && !host.mcu.runs_held()
        }))
    }

    /// [`orbe_mcu::Mcu::held_shares`].
    pub(crate) fn held_shares(&self, from: Time, to: Time) -> [f64; 2] {
        each!(self, host => host.mcu.held_shares(from, to))
    }

    #[inline]
    pub(crate) fn lows(&self) -> [f64; 2] {
        each!(self, host => host.lows)
    }

    pub(crate) fn set_lows(&mut self, lows: [f64; 2]) {
        each!(self, host => host.lows = lows)
    }

    pub(crate) fn i2c_open(&self) -> bool {
        each!(self, host => host.mcu.i2c_open())
    }

    /// See [`orbe_mcu::Mcu::i2c_low_spans`].
    pub(crate) fn i2c_low_spans(&self, from: Time, to: Time) -> [LowSpans; 2] {
        each!(self, host => host.mcu.i2c_low_spans(from, to))
    }

    /// The share of the time from `from` to `to`, a later one, that `SCL` and `SDA` of its I2C bus
    /// of records would be low on their edges.
    pub(crate) fn i2c_lows(&self, from: Time, to: Time) -> [f64; 2] {
        let whole = (to.as_ps() - from.as_ps()) as f64;
        (self.i2c_low_spans(from, to)).map(|spans| low_ps(&spans, from, to) as f64 / whole)
    }

    /// Ramps its supply's conductance over `ps` picoseconds at each change of its load from
    /// now on. Set once, when its chip is built.
    pub(crate) fn ramp_load(&mut self, ps: u64) {
        each!(self, host => host.ramp = ps)
    }

    /// The changes of its load whose ramps may not have ended, oldest first.
    #[inline]
    pub(crate) fn load_changes(&self) -> &[LoadChange] {
        each!(self, host => &host.changes)
    }

    /// The volts of its samples at `at`, and each world quantity it reads that the scene
    /// declares.
    pub(crate) fn sample(&mut self, world: &crate::world::World, at: Time, volts: &[f64]) {
        each!(self, host => host.sample(world, at, volts))
    }

    pub(crate) fn input(&mut self, at: Time, levels: &[bool]) {
        each!(self, host => host.mcu.input(at, levels))
    }

    pub(crate) fn deliver(
        &mut self,
        through: Time,
        sent: impl FnMut(Frame),
        saw: impl FnMut(Phase),
    ) {
        each!(self, host => host.mcu.deliver(through, sent, saw))
    }

    pub(crate) fn answered(&mut self, at: Time, miso: &[u8]) {
        each!(self, host => host.mcu.answered(at, miso))
    }

    pub(crate) fn records(&self) -> &[Record] {
        each!(self, host => &host.records)
    }

    pub(crate) fn drain_records(&mut self, through: Time, sent: impl FnMut(Record)) {
        each!(self, host => host.drain_records(through, sent))
    }

    pub(crate) fn fault(&self) -> Option<(Time, orbe_mcu::Fault)> {
        each!(self, host => host.mcu.fault())
    }

    pub(crate) fn notes(&self, through: Time) -> Vec<(Time, Note)> {
        each!(self, host => host.mcu.notes(through))
    }

    pub(crate) fn read(&self, output: usize) -> Option<Time> {
        each!(self, host => host.mcu.read(output))
    }

    pub(crate) fn reads_asked(&mut self, outputs: &[usize]) {
        each!(self, host => host.mcu.reads_asked(outputs))
    }

    /// Whether its ROM and its bootloader run for longer than a pin may float before
    /// `chip.floating_input` names it. An ESP32 starts its program about 105 ms after a reset.
    pub(crate) fn boots_long(&self) -> bool {
        matches!(self, Mcu::Esp32(_))
    }

    /// Whether it has a radio, which makes it a station on the air.
    pub(crate) fn radio(&self) -> bool {
        each!(self, host => host.mcu.radio())
    }

    pub(crate) fn tuned(&self) -> Option<Channel> {
        each!(self, host => host.mcu.tuned())
    }

    /// Whether it can use a network its radio joined.
    pub(crate) fn linked(&self) -> bool {
        each!(self, host => host.mcu.linked())
    }

    /// The frame it put on the air that ended at its stop, until the landing there.
    pub(crate) fn aired(&self) -> Option<&AirFrame> {
        each!(self, host => host.aired.as_ref())
    }

    pub(crate) fn drop_aired(&mut self) {
        each!(self, host => host.aired = None)
    }

    pub(crate) fn hear(&mut self, at: Time, frame: &AirFrame, signal: Heard) -> Ack {
        each!(self, host => host.mcu.hear(at, frame, signal))
    }

    pub(crate) fn acked(&mut self, at: Time, ack: Ack) {
        each!(self, host => host.mcu.acked(at, ack))
    }
}
