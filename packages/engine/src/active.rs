//! The active chip seam: a chip whose core runs on the circuit's clock. Its core sees the time,
//! names its own future events, holds state no stamp reads, and samples a voltage at a time it
//! picks. The circuit sees its drive image, one `Drive` per output pin, and a device's draw from
//! its supply. `docs/engine/engine.md`, Active chips, holds the loop's protocol.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use orbe_mcu::{Frame, Phase};
use orbe_model::air::{Ack, AirFrame, Channel, Signal as Heard};
use orbe_model::{Draw, Drawn, Drive, Event, Quantity, Shifted, Shows, Stop, Time, View};

use crate::netlist::{NetId, Netlist, PartId};

pub(crate) mod duty;
pub(crate) mod i2c;
mod looks;
pub(crate) mod native;
pub(crate) mod onewire;
pub(crate) mod pulse;
pub(crate) mod replay;
pub(crate) mod route;
#[cfg(test)]
pub(crate) mod script;
pub(crate) mod spi;
pub(crate) mod spi_pins;

use crate::device::{
    ahct125, axp2101, bmp280, cst816, cst9217, dht22, ds18b20, ds3231, hc_sr04, hc595, hd44780,
    hd44780_i2c, max7219, mpu6050, neo6m, pulses_replay, qmi8658, sg90, spi_replay, ssd1306,
    st77916, tft, ws2812,
};
use crate::mcu::{self, Mcu, atmega328p, esp32s3};
use looks::Looks;
pub use looks::Places;
use native::{Env, Hosted};

use crate::device::Declared;
use crate::diagnostic::{Diagnostic, LinkLevel};
use crate::display::Rectangle;
use crate::i2c::I2cRow;
use crate::inputs::BAND_HOLD_PS;
use crate::link::{Answers, LinkRow, Record, RecordKind};
use crate::name::{Name, Ref};

use crate::serial::SerialByte;

use crate::air::{self, Air, HeldRow, Net};
use crate::chip::Active;
use crate::mna::{Solution, System};
use crate::newton::Circuit;
use crate::watch::{Levels, Signal, Watch};
use crate::world::World;

/// One side of an output stage, through `resistance`. The high stage sits `drop` below VCC, and
/// the low stage `drop` above GND.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stage {
    /// Volt.
    pub(crate) drop: f64,
    /// Ohm, greater than 0.
    pub(crate) resistance: f64,
}

/// An output pin and the stages that drive it from the chip's rails.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Output {
    pub(crate) pin: NetId,
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    pub(crate) high: Stage,
    pub(crate) low: Stage,
    /// Ohm, greater than 0. `None` on a pin whose core never drives [`Drive::PullUp`].
    pub(crate) pull_up: Option<f64>,
    /// Ohm, greater than 0. Alternate pull-up resistance when the core asserts `strong_pull_up`
    /// alongside [`Drive::PullUp`] (such as the ESP32-S3 USB PHY's D+ pull-up on GPIO20).
    pub(crate) strong_pull_up: Option<f64>,
    /// Ohm, greater than 0, to GND while its core pulls the pin down. `None` on a pin that never
    /// pulls down, where a pull-down its core reports is not stamped.
    pub(crate) pull_down: Option<f64>,
    /// Ohm, greater than 0, to VCC and again to GND in every drive state. `None` on a pin that
    /// leaks nothing.
    pub(crate) leakage: Option<f64>,
}

/// A chip's own draw: a conductance from its supply pin to its ground pin, one for each load
/// its core reports. With a `ramp`, each change of load moves the conductance linearly over
/// `ramp` ps from where it was, and changes that overlap add.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Supply {
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    /// Siemens, at least 0, by [`Core::load`]. Shared with every copy of the circuit.
    pub(crate) conductances: Arc<[f64]>,
    /// Picoseconds a change of load takes, or 0 when the conductance steps at the change.
    pub(crate) ramp: u64,
    /// The LED loads on the lines its core holds while they run as records, each drawn by its
    /// line's share in [`Core::held_level`]. Empty on a chip that holds none.
    pub(crate) held: Arc<[route::HeldLoad]>,
    /// For `SCL` and `SDA` of its I2C bus of records, what a low changes at its pull-ups' rails.
    /// The lines stay high as records, so it is stamped here, by the line's share in
    /// [`Core::lows`].
    pub(crate) lows: [Option<Low>; 2],
}

/// What a low on one line of an I2C bus of records changes at the rails of its pull-ups: each
/// conductance, in siemens, and the nets it runs between. A high line joins its rails through the
/// pull-ups, and a low one takes each of them to ground.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Low {
    /// The chip's output on the line.
    pub(crate) output: usize,
    /// While that output's own pull-up is off, and while it is on.
    pub(crate) own: [Arc<[(NetId, NetId, f64)]>; 2],
}

impl Low {
    /// A low through `ohms`, on a line that `pulls` hold up, each a rail and siemens. The chip's own
    /// pull-up `own` is one more, while it is on.
    pub(crate) fn new(
        output: usize,
        pulls: &[(NetId, f64)],
        own: Option<(NetId, f64)>,
        ohms: f64,
    ) -> Low {
        let changes = |pulls: Vec<(NetId, f64)>| {
            let all: f64 = pulls.iter().map(|(_, siemens)| siemens).sum();
            let down = all + 1.0 / ohms;
            let mut changes = Vec::new();
            for (k, &(rail, siemens)) in pulls.iter().enumerate() {
                changes.push((rail, NetId::GROUND, siemens / ohms / down));
                for &(other, more) in &pulls[..k] {
                    changes.push((rail, other, siemens * more * (1.0 / down - 1.0 / all)));
                }
            }
            changes.into()
        };
        let with = pulls.iter().copied().chain(own).collect();
        Low {
            output,
            own: [changes(pulls.to_vec()), changes(with)],
        }
    }
}

impl Supply {
    /// A supply from `vcc` to `gnd` that draws nothing of its own at any of an ATmega328P's loads.
    pub(crate) fn idle(vcc: NetId, gnd: NetId) -> Supply {
        Supply {
            vcc,
            gnd,
            conductances: [0.0, 0.0].into(),
            ramp: 0,
            held: Arc::from([]),
            lows: [None, None],
        }
    }

    /// The conductance in force for `core` at `at`, which is at or after its last stop.
    pub(crate) fn conductance(&self, core: &Core, at: Time) -> f64 {
        let g = &self.conductances;
        let mut now = g[usize::from(core.load())];
        if self.ramp > 0 {
            let ramp = self.ramp as f64;
            for change in core.load_changes() {
                let since = at.as_ps().saturating_sub(change.at.as_ps());
                if since < self.ramp {
                    let left = 1.0 - since as f64 / ramp;
                    now -= (g[usize::from(change.to)] - g[usize::from(change.from)]) * left;
                }
            }
        }
        now
    }

    /// Stamps what the LED loads on its held lines would draw on their edges past what they
    /// draw at the levels the lines hold: each line's share of the current its loads draw at
    /// the level that lights them, linearised at `x`. `shares` are the shares from the core's
    /// last commit to its next stop, as [`Core::held_level`] gives them, so the supply draws the
    /// charge the edges would by each stop, such as the latch at the end of a burst, without a
    /// step at each byte.
    fn stamp_held(&self, shares: [f64; 2], sys: &mut System, x: &Solution) {
        let volts = x.voltage(self.vcc) - x.voltage(self.gnd);
        for load in self.held.iter() {
            let share = load.signed(&shares);
            if share == 0.0 {
                continue;
            }
            let (amps, slope) = load.draw(volts);
            sys.conductance(self.vcc, self.gnd, share * slope);
            sys.current(self.vcc, self.gnd, share * (amps - slope * volts));
        }
    }

    /// Whether the held loads' stamp at `after` is the one at `before` within Newton's bounds,
    /// as [`draw_settled`] judges a device's draw.
    fn held_settled(&self, shares: [f64; 2], before: &Solution, after: &Solution) -> bool {
        let old_v = before.voltage(self.vcc) - before.voltage(self.gnd);
        let new_v = after.voltage(self.vcc) - after.voltage(self.gnd);
        self.held.iter().all(|load| {
            let share = load.signed(&shares);
            if share == 0.0 {
                return true;
            }
            let (old_i, old_g) = load.draw(old_v);
            let (new_i, new_g) = load.draw(new_v);
            let linear = share * (old_i + old_g * (new_v - old_v));
            let (new_i, old_g, new_g) = (share * new_i, share * old_g, share * new_g);
            let i_scale = linear.abs().max(new_i.abs());
            let g_scale = old_g.abs().max(new_g.abs());
            (linear - new_i).abs() <= 1e-11 * i_scale + 1e-15
                && (new_g - old_g).abs() <= 1e-5 * g_scale + 1e-12
        })
    }

    /// Whether a change of `core`'s load from `before` to `after` changes the conductance at
    /// the change. One that ramps starts where the conductance was.
    fn steps(&self, before: u8, after: u8) -> bool {
        self.ramp == 0
            && self.conductances[usize::from(before)] != self.conductances[usize::from(after)]
    }
}

/// An active chip as the circuit sees it. Read-only for the whole analysis.
#[derive(Clone, Debug)]
pub(crate) struct Chip {
    /// `None` only on the network and on a test's script chip, which no netlist part builds.
    pub(crate) part: Option<PartId>,
    /// In the order of its core's image.
    pub(crate) outputs: Vec<Output>,
    /// The levels its core reads, in the order its core reads them.
    pub(crate) watches: Vec<Watch>,
    /// Its logic signals in name order, each with the index of the watch whose level it shows.
    pub(crate) signals: Vec<(&'static str, usize)>,
    /// The voltages its core reads at a sample, in the order it reads them.
    pub(crate) samples: Vec<Signal>,
    /// The datasheet name of each USART its core sends on, in its core's order.
    pub(crate) usarts: &'static [&'static str],
    /// Whether its core has a TWI master, whose phases go to `i2c.csv`.
    pub(crate) twi: bool,
    /// Whether its core sends records, which go to `link.csv`. A chip that also takes `Pulses`
    /// records relays them: it sends on only what its line brought.
    pub(crate) sends: bool,
    /// Its own draw from its supply, one conductance for each load its core reports. `None` on
    /// a chip that draws nothing but what its outputs pass.
    pub(crate) supply: Option<Supply>,
    /// The supply and ground nets its device's [`Draw`] runs between. `None` on a chip whose
    /// core draws nothing that way.
    pub(crate) draw: Option<(NetId, NetId)>,
    /// The records it takes.
    pub(crate) takes: Takes,
    /// The core at power-on.
    pub(crate) core: Core,
}

/// The nets of a chip's SPI target pins. It takes each `Spi` record whose CS and SCLK are on
/// these nets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpiTarget {
    pub(crate) cs: NetId,
    pub(crate) sclk: NetId,
    /// Package pin indices of `CS`, `SCLK`, and `D0` to `D3` on a netlist part. `None` on a
    /// test-only chip with no netlist part.
    pub(crate) pins: Option<[usize; 6]>,
    /// For a shift register that shifts on every `SCLK` edge whatever its `CS` reads, as a
    /// MAX7219 does, how many such registers sit before it in its chain, each one's serial out
    /// on the next one's `D0`, and 0 for the chain's head. It takes every record on its `SCLK`
    /// line, and its `CS` pin is a latch. `None` for a target its `CS` frames.
    pub(crate) shifts: Option<u8>,
    /// The chip's watch on `CS`, for a target its `CS` frames, so a change of it inside a
    /// transfer is seen. `None` for a shift register and a test-only chip.
    pub(crate) cs_watch: Option<usize>,
    /// The chip's watch on its reset pin, active low, for a target `cs_watch` names that has one.
    pub(crate) reset_watch: Option<usize>,
    /// It also reads the edges of its pins, so a line that needs them may keep them.
    pub(crate) edges: bool,
}

impl SpiTarget {
    /// Whether it is framed by its `CS` and reads its pins where no message comes.
    pub(crate) fn reads_edges(&self) -> bool {
        self.edges && self.shifts.is_none()
    }
}

/// The record pins of a chip: its SPI target's, and the pin that takes `Duty` records. A chip
/// with neither takes no record.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Takes {
    pub(crate) spi: Option<SpiTarget>,
    /// Its I2C target's `SCL` and `SDA`, which take `I2c` records.
    pub(crate) i2c: Option<I2cTake>,
    pub(crate) duty: Option<NetId>,
    /// Package pin index of the `Duty` input on a netlist part (`BLK`).
    pub(crate) duty_pin: Option<usize>,
    pub(crate) pulses: Option<NetId>,
    /// Package pin index of the `Pulses` input on a netlist part (`DIN`, `SIGNAL`).
    pub(crate) pulses_pin: Option<usize>,
    /// What its `Pulses`, `Spi` and `Duty` inputs read and take. A record reaches them only
    /// when the sender's levels, through the resistors on the line, meet these. `None` on a
    /// test-only chip, which takes whatever level it is sent.
    pub(crate) levels: Option<InputLevels>,
}

/// The nets of an I2C target's `SCL` and `SDA`, the watches its engine reads as those, and their
/// package pin indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct I2cTake {
    pub(crate) scl: NetId,
    pub(crate) sda: NetId,
    pub(crate) pins: [usize; 2],
}

/// The levels a record-taking input reads, as fractions of its own supply over its ground or
/// as volts over its ground, and the voltage its rating takes past those rails.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InputLevels {
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    /// The highest level it reads as low, its typical falling switch point or its VIL.
    pub(crate) low: f64,
    /// The level it reads as high above, its typical rising switch point or its VIH.
    pub(crate) high: f64,
    /// The guaranteed `VIL` and `VIH` when `low` and `high` are where a typical part switches
    /// inside them. A level the line settles to between the two warns `chip.input_level` as a
    /// margin case, and the record still lands.
    pub(crate) band: Option<(f64, f64)>,
    /// The levels are volts over its ground, as a sheet gives them for an input whose switch
    /// points do not follow its supply, such as a MAX7219's 0.8 V and 3.5 V. Otherwise they are
    /// fractions of its supply.
    pub(crate) volts: bool,
    /// Volt past `GND` below that the input's absolute maximum rating takes. `None` when the
    /// part rates none.
    pub(crate) below: Option<f64>,
    /// Where the input's absolute maximum rating ends above: past `VCC`, or at a fixed volt over
    /// `GND`, as a MAX7219's 6 V on its logic inputs is. `None` when the part rates none.
    pub(crate) above: Option<crate::ratings::Ceiling>,
    /// The supply it reads at, as its model has it.
    pub(crate) floor: Floor,
}

impl InputLevels {
    /// Volt over its ground of `level`, one of its levels, with its supply `span` volts.
    pub(crate) fn at(&self, level: f64, span: f64) -> f64 {
        if self.volts { level } else { level * span }
    }

    /// Volt over its ground of its highest low, with its supply `span` volts.
    pub(crate) fn low_at(&self, span: f64) -> f64 {
        self.at(self.low, span)
    }

    /// Volt over its ground of the level it reads as high above, with its supply `span` volts.
    pub(crate) fn high_at(&self, span: f64) -> f64 {
        self.at(self.high, span)
    }
}

/// The supply a record-taking input reads at: as its model has it, so a record taken and the
/// same edges in full physics agree. Under it the part reads nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Floor {
    /// The model keeps no floor of its own. It reads at its part's rated minimum supply, or at
    /// any supply over its ground when the part rates none.
    Rated,
    /// While the chip's own watch at this index reads high: a supply watch the model powers on
    /// and off by, release band and all.
    Watch(usize),
    /// At and above this many volts over its ground: a floor the model reads on each landing's
    /// supply, with no band.
    Volts(f64),
}

/// A core's state, everything it remembers. `Clone` is the checkpoint.
///
/// Every kind keeps this contract:
/// - `run_until(limit)` runs from the last time it reached and stops at the first time in
///   `(reached, limit]` where its image may change, it samples, or a byte's stop bit ends on one
///   of its USARTs, or returns `None` once it has done everything up to `limit`. Two calls to
///   `l1` then `l2` leave the state one call to `l2` does. All of a time's effects are one stop.
/// - A clocked kind runs to cycle `floor(limit_ps * f / 1e12)` and puts a stop at cycle `c` at
///   `ceil(c * 1e12 / f)` ps, counting from its clock domain's last frequency change.
/// - `sample`, `input` and `take` never change the image. What they cause comes at least 1 ps
///   later.
/// - Each record a core sends ends at a stop with `record` set, and the core holds it from that
///   stop until `drain_records` takes it. A core numbers its records from 0, and the count
///   carries in its copies.
/// - A core makes each display row at the time of the call that closed the write, and holds
///   it until `drain_rows` takes it. A core that takes records makes them only in `take`, at the
///   landing's time. A device on a bus, such as an I2C target, makes one in the call that closes
///   it, which may be an input on a twin, before the landing that commits it.
/// - `input`, `take`, `deliver`, `drain_records` and `drain_rows` read nothing but the core and
///   their arguments, so they take two equal cores to two equal cores. A clone shares only what
///   no call writes: the AVR core's flash and decoded ops behind an `Arc`, a replay's records,
///   a script core's script, and the network's scene data.
/// - A station holds the frame it put on the air from the stop where it ended until the landing
///   there hands it on. What `hear` and `acked` cause comes at least 1 ps later.
#[derive(Debug)]
pub(crate) enum Core {
    /// A device on the `orbe-model` contract.
    Device(Box<dyn Hosted>),
    /// A microcontroller on the `orbe-mcu` contract.
    Mcu(Mcu),
    /// The netlist's network, a station on the air with no part.
    Net(Box<Net>),
    #[cfg(test)]
    Script(Box<script::Core>),
}

impl Clone for Core {
    fn clone(&self) -> Self {
        match self {
            Core::Device(core) => Core::Device(core.boxed()),
            Core::Mcu(mcu) => Core::Mcu(mcu.clone()),
            Core::Net(net) => Core::Net(net.clone()),
            #[cfg(test)]
            Core::Script(core) => Core::Script(core.clone()),
        }
    }

    /// Reuses the buffers of a core of the same kind. Every landing copies each core it commits
    /// over that core's last commit. A copy of an `esp32s3` core starts with an empty table of
    /// decoded instructions, and one over an `esp32s3` keeps that core's table when it holds on
    /// the source's code. So the committed core holds no table, and a rewind keeps the running
    /// core's unless the code changed since the commit.
    fn clone_from(&mut self, source: &Self) {
        match self {
            Core::Device(core) => match source {
                Core::Device(source) => core.copy_from(&**source),
                Core::Mcu(_) | Core::Net(_) => *self = source.clone(),
                #[cfg(test)]
                Core::Script(_) => *self = source.clone(),
            },
            Core::Mcu(mcu) => match source {
                Core::Mcu(source) => mcu.clone_from(source),
                Core::Device(_) | Core::Net(_) => *self = source.clone(),
                #[cfg(test)]
                Core::Script(_) => *self = source.clone(),
            },
            Core::Net(net) => match source {
                Core::Net(source) => net.clone_from(source),
                Core::Device(_) | Core::Mcu(_) => *self = source.clone(),
                #[cfg(test)]
                Core::Script(_) => *self = source.clone(),
            },
            #[cfg(test)]
            Core::Script(_) => *self = source.clone(),
        }
    }
}

impl Core {
    fn run_until(&mut self, env: Env<'_>, limit: Time) -> Option<Stop> {
        use crate::profile::{Part, timed};
        match *self {
            Core::Device(ref mut core) => timed(Part::Device, || core.run_until(env, limit)),
            Core::Mcu(ref mut mcu) => timed(Part::Chip, || mcu.run_until(limit)),
            Core::Net(ref mut net) => timed(Part::Network, || net.run_until(limit)),
            #[cfg(test)]
            Core::Script(ref mut core) => core.run_until(limit),
        }
    }

    /// [`orbe_model::Device::shifted`], or `None` for a core that is no such device.
    pub(crate) fn shifted(&self) -> Option<Shifted> {
        match *self {
            Core::Device(ref core) => core.shifted(),
            _ => None,
        }
    }

    /// The I2C bus the core hosts as a target, by the watches it reads as SCL and SDA.
    pub(crate) fn i2c_bus(&self) -> Option<i2c::Bus> {
        match *self {
            Core::Device(ref core) => core.i2c_bus(),
            _ => None,
        }
    }

    pub(crate) fn drive(&self) -> &[Drive] {
        match *self {
            Core::Device(ref core) => core.drive(),
            Core::Mcu(ref mcu) => mcu.drive(),
            Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(ref core) => core.drive(),
        }
    }

    /// [`orbe_model::Device::MIN_SUPPLY_V`], or `None` for a core that drives at any supply.
    pub(crate) fn min_supply_v(&self) -> Option<f64> {
        match *self {
            Core::Device(ref core) => core.min_supply_v(),
            Core::Mcu(_) | Core::Net(_) => None,
            #[cfg(test)]
            Core::Script(_) => None,
        }
    }

    /// [`orbe_model::Device::release_supply_v`], or `None` for a core that drives at any supply.
    pub(crate) fn release_supply_v(&self) -> Option<f64> {
        match *self {
            Core::Device(ref core) => core.release_supply_v(),
            Core::Mcu(_) | Core::Net(_) => None,
            #[cfg(test)]
            Core::Script(_) => None,
        }
    }

    /// Whether the host samples it at every accepted step.
    pub(crate) fn tracks_supply(&self) -> bool {
        match self {
            Core::Device(core) => core.tracks_supply(),
            Core::Mcu(_) | Core::Net(_) => false,
            #[cfg(test)]
            Core::Script(_) => false,
        }
    }

    /// [`orbe_model::Device::margin`] on `volts`, its samples' volts. Infinite for a core that
    /// holds nothing between landings.
    fn margin(&self, volts: &[f64]) -> f64 {
        match self {
            Core::Device(core) => core.margin(volts),
            Core::Mcu(_) | Core::Net(_) => f64::INFINITY,
            #[cfg(test)]
            Core::Script(_) => f64::INFINITY,
        }
    }

    /// The shaft angle in millidegrees at `at`, when the device shows one.
    pub(crate) fn angle_at(&self, at: Time) -> Option<i32> {
        match self {
            Core::Device(core) => core.angle_at(at),
            Core::Mcu(_) | Core::Net(_) => None,
            #[cfg(test)]
            Core::Script(_) => None,
        }
    }

    /// What its device draws from its supply, as at its last stop. Only a device draws so.
    pub(crate) fn draw(&self) -> Draw {
        match *self {
            Core::Device(ref core) => core.draw(),
            Core::Mcu(_) | Core::Net(_) => Draw::NONE,
            #[cfg(test)]
            Core::Script(_) => Draw::NONE,
        }
    }

    /// What its device draws from its supply while its supply gate is off.
    pub(crate) fn released_draw(&self) -> Draw {
        match *self {
            Core::Device(ref core) => core.released_draw(),
            Core::Mcu(_) | Core::Net(_) => Draw::NONE,
            #[cfg(test)]
            Core::Script(_) => Draw::NONE,
        }
    }

    /// What its device draws from its supply under `gate`, `None` for a chip with no supply gate.
    pub(crate) fn gated_draw(&self, gate: Option<SupplyGate>) -> Draw {
        match gate {
            Some(SupplyGate {
                on: false,
                loads: false,
            }) => self.released_draw(),
            _ => self.draw(),
        }
    }

    /// Resets the core's device, port and cached image as part of a supply-gate release.
    pub(crate) fn supply_released(&mut self) {
        match *self {
            Core::Device(ref mut core) => core.supply_released(),
            Core::Mcu(_) | Core::Net(_) => {}
            #[cfg(test)]
            Core::Script(_) => {}
        }
    }

    /// Initializes the core's device and cached image as part of a supply-gate power-up.
    pub(crate) fn supply_powered(&mut self, levels: orbe_model::Levels) {
        match *self {
            Core::Device(ref mut core) => core.supply_powered(levels),
            Core::Mcu(_) | Core::Net(_) => {}
            #[cfg(test)]
            Core::Script(_) => {}
        }
    }

    /// Applies one supply-gate transition to the core.
    pub(crate) fn apply_gate_switch(&mut self, switch: GateSwitch) {
        match switch {
            GateSwitch::Released => self.supply_released(),
            GateSwitch::Powered(levels) => self.supply_powered(levels),
        }
    }

    /// Whether each output pulls down, in the order of its image, or empty when none does. Only a
    /// microcontroller says so, and only at a stop.
    pub(crate) fn pulled_down(&self) -> &[bool] {
        match *self {
            Core::Mcu(ref mcu) => mcu.pulled_down(),
            Core::Device(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(ref core) => core.pulled_down(),
        }
    }

    /// Whether output `output`'s pin pulls down to its GND, which its `Output` stamps only when
    /// it has a pull-down.
    pub(crate) fn pulls_down(&self, output: usize) -> bool {
        self.pulled_down().get(output).copied().unwrap_or(false)
    }

    /// Whether each `Drive::PullUp` output uses its strong pull-up resistor, or empty when none
    /// does. Only a microcontroller says so, and only at a stop.
    pub(crate) fn strong_pull_up(&self) -> &[bool] {
        match *self {
            Core::Mcu(ref mcu) => mcu.strong_pull_up(),
            Core::Device(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(_) => &[],
        }
    }

    /// Whether output `output`'s [`Drive::PullUp`] stamps `Output::strong_pull_up`.
    pub(crate) fn pulls_up_strong(&self, output: usize) -> bool {
        self.strong_pull_up().get(output).copied().unwrap_or(false)
    }

    /// How many times each output halves the strength of its stages, or empty when none does.
    /// Only a microcontroller says so, and only at a stop.
    pub(crate) fn weaker(&self) -> &[u8] {
        match *self {
            Core::Mcu(ref mcu) => mcu.weaker(),
            Core::Device(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(_) => &[],
        }
    }

    /// `ohms`, a stage's resistance at its strongest, as output `output` drives through it.
    pub(crate) fn weakened(&self, output: usize, ohms: f64) -> f64 {
        halved(ohms, self.weaker().get(output).copied().unwrap_or(0))
    }

    /// `ohms` as the weakest stage its outputs can have drives through it.
    pub(crate) fn weakest(&self, ohms: f64) -> f64 {
        match *self {
            Core::Mcu(ref mcu) => halved(ohms, mcu.weakest()),
            Core::Device(_) | Core::Net(_) => ohms,
            #[cfg(test)]
            Core::Script(_) => ohms,
        }
    }

    /// Which of its own supply conductances is in force, which changes its draw as a drive
    /// change does. Only a microcontroller says so, and only at a stop.
    pub(crate) fn load(&self) -> u8 {
        match *self {
            Core::Mcu(ref mcu) => mcu.load(),
            Core::Device(_) | Core::Net(_) => 0,
            #[cfg(test)]
            Core::Script(_) => 0,
        }
    }

    /// The shares of the lines it holds as records that its supply draws for, from its last
    /// commit to its next stop, as [`Core::settle_held`] set them. Only a microcontroller
    /// draws so.
    pub(crate) fn held_level(&self) -> [f64; 2] {
        match *self {
            Core::Mcu(ref mcu) => mcu.held_level(),
            Core::Device(_) | Core::Net(_) => [0.0; 2],
            #[cfg(test)]
            Core::Script(_) => [0.0; 2],
        }
    }

    /// Whether a commit at `at` leaves [`Core::held_level`] as it is.
    fn keeps_held(&self, at: Time) -> bool {
        match *self {
            Core::Mcu(ref mcu) => mcu.keeps_held(at),
            _ => true,
        }
    }

    /// At a commit at `at`, sets [`Core::held_level`] to the mean share of each held line from
    /// `at` to its next stop, which a copy run on from here finds, or to [`HELD_LOOK_PS`] past
    /// `at` when it stops no sooner. The steps up to that stop then draw what each byte's edges
    /// would in all, at one level, so the supply moves no more often than the drives do.
    fn settle_held(&mut self, at: Time) {
        if let Core::Mcu(ref mut mcu) = *self {
            mcu.settle_held(at, Time::from_ps(at.as_ps().saturating_add(HELD_LOOK_PS)));
        }
    }

    /// The share of the time up to its next stop that `SCL` and `SDA` of its I2C bus of records
    /// would be low, which its supply draws for.
    pub(crate) fn lows(&self) -> [f64; 2] {
        match *self {
            Core::Mcu(ref mcu) => mcu.lows(),
            _ => [0.0; 2],
        }
    }

    /// The changes of its load whose ramps may not have ended, oldest first. Empty on a core
    /// whose supply steps.
    pub(crate) fn load_changes(&self) -> &[crate::mcu::LoadChange] {
        match *self {
            Core::Mcu(ref mcu) => mcu.load_changes(),
            Core::Device(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(_) => &[],
        }
    }

    /// The outputs [`Self::read`] is ever asked of, before the run.
    pub(crate) fn reads_asked(&mut self, outputs: &[usize]) {
        if let Core::Mcu(ref mut mcu) = *self {
            mcu.reads_asked(outputs);
        }
    }

    /// When its firmware first read output `output`'s pin as a digital input since the pin's
    /// drive last turned off, as far as it has run. Only a microcontroller says so.
    fn read(&self, output: usize) -> Option<Time> {
        match *self {
            Core::Mcu(ref mcu) => mcu.read(output),
            Core::Device(_) | Core::Net(_) => None,
            #[cfg(test)]
            Core::Script(_) => None,
        }
    }

    /// The volts of each of its samples at its stop at `at`.
    fn sample(&mut self, env: Env<'_>, at: Time, volts: &[f64]) {
        match *self {
            Core::Device(ref mut core) => core.sample(env, at, volts),
            Core::Mcu(ref mut mcu) => mcu.sample(env.world, at, volts),
            Core::Net(_) => unreachable!("the network samples nothing"),
            #[cfg(test)]
            Core::Script(ref mut core) => core.sample(at, volts),
        }
    }

    /// Its watches' levels from `at` on.
    fn input(&mut self, env: Env<'_>, at: Time, levels: &[bool]) {
        match *self {
            Core::Device(ref mut core) => core.input(env, at, levels),
            Core::Mcu(ref mut mcu) => mcu.input(at, levels),
            Core::Net(_) => debug_assert!(levels.is_empty(), "the network watches nothing"),
            #[cfg(test)]
            Core::Script(ref mut core) => core.input(at, levels),
        }
    }

    /// Takes each byte a USART sent whose stop bit ended at or before `through`, in the order
    /// they ended on each USART, and each TWI phase that ended by then, in the order they
    /// ended. Drops every SPI byte, which no output reads. The network instead hands over and
    /// drops each row it made by then, in the order it made them.
    fn deliver(
        &mut self,
        through: Time,
        sent: impl FnMut(Frame),
        saw: impl FnMut(Phase),
        made: impl FnMut(HeldRow),
    ) {
        match *self {
            Core::Mcu(ref mut mcu) => mcu.deliver(through, sent, saw),
            Core::Net(ref mut net) => net.drain_rows(through, made),
            Core::Device(_) => {}
            #[cfg(test)]
            Core::Script(ref mut core) => core.deliver(through, sent),
        }
    }

    /// The records it sent that it still holds, in the order it sent them.
    fn records(&self) -> &[Record] {
        match *self {
            Core::Device(ref core) => core.records(),
            Core::Mcu(ref mcu) => mcu.records(),
            Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(ref core) => core.records(),
        }
    }

    /// Hands over and drops each record it holds that ended at or before `through`, in the
    /// order it sent them.
    fn drain_records(&mut self, through: Time, mut sent: impl FnMut(Record)) {
        match *self {
            Core::Device(ref mut core) => core.drain_records(through, &mut sent),
            Core::Mcu(ref mut mcu) => mcu.drain_records(through, sent),
            Core::Net(_) => {}
            #[cfg(test)]
            Core::Script(ref mut core) => core.drain_records(through, sent),
        }
    }

    /// Takes the records that end at `at` on its record pins, ordered by end, then by sender name,
    /// then by sequence.
    fn take(&mut self, env: Env<'_>, at: Time, records: &[LinkRow], answers: &mut Answers) {
        match *self {
            Core::Device(ref mut core) => core.take(env, at, records, answers),
            Core::Mcu(_) | Core::Net(_) => {
                unreachable!(
                    "a chip with no record pins took {} records at {at:?}",
                    records.len()
                )
            }
            #[cfg(test)]
            Core::Script(ref mut core) => core.take(at, records),
        }
    }

    /// The bytes the targets answered on MISO to the SPI record it sent that ended at `at`.
    fn answered(&mut self, at: Time, miso: &[u8]) {
        match *self {
            Core::Mcu(ref mut mcu) => mcu.answered(at, miso),
            Core::Device(_) => unreachable!("a device sends no record that reads"),
            Core::Net(_) => unreachable!("the network sends no record"),
            #[cfg(test)]
            Core::Script(_) => unreachable!("a script sends no record that reads"),
        }
    }

    /// Hands over and drops each display row it made, with its time, in the order it made them.
    fn drain_rows(&mut self, mut sent: impl FnMut(Time, Drawn)) {
        match *self {
            Core::Device(ref mut core) => core.drain_rows(&mut sent),
            Core::Mcu(_) | Core::Net(_) => {}
            #[cfg(test)]
            Core::Script(_) => {}
        }
    }

    /// The records it started by `at` and has not ended, where every stop by `at` has landed.
    /// `ahead` is its copy run on from there.
    fn in_flight(&self, ahead: &Core, at: Time) -> Vec<Record> {
        match (self, ahead) {
            (Core::Device(dev), _) => dev.in_flight(at),
            (Core::Mcu(chip), Core::Mcu(copy)) => chip.in_flight(copy, at),
            (Core::Mcu(_), _) => unreachable!("a copy is of its core's kind"),
            (Core::Net(_), _) => Vec::new(),
            #[cfg(test)]
            (Core::Script(_), _) => Vec::new(),
        }
    }

    /// The part sent by `by` of one `Pulses` record that is still coming, read at `at`.
    fn cut(&mut self, env: Env<'_>, at: Time, by: Time, record: &Record) {
        if let Core::Device(core) = self {
            core.cut(env, at, by, record);
        }
    }

    /// What passes on to a device's output from its line, when it passes edges on.
    fn relay(&self) -> Option<&pulse::Relay> {
        match self {
            Core::Device(core) => core.relay(),
            _ => None,
        }
    }

    /// The edges it passed on that were due by `through`, as a record that ends there.
    fn send_on(&mut self, through: Time) -> Option<Record> {
        match self {
            Core::Device(core) => core.relay_mut()?.send(through),
            _ => None,
        }
    }

    /// Keeps every change of what an LED chain shows, for a run that writes them.
    fn keep_shown(&mut self) {
        match self {
            Core::Device(core) => core.keep_shown(),
            Core::Mcu(_) | Core::Net(_) => {}
            #[cfg(test)]
            Core::Script(_) => {}
        }
    }

    /// What it shows besides its drives, as its device declares.
    fn shows(&self) -> Shows {
        match self {
            Core::Device(core) => core.shows(),
            Core::Mcu(_) | Core::Net(_) => Shows::Nothing,
            #[cfg(test)]
            Core::Script(_) => Shows::Nothing,
        }
    }

    /// What the device shows now. A chip shows nothing.
    fn view(&self) -> View<'_> {
        match self {
            Core::Device(core) => core.view(),
            Core::Mcu(_) | Core::Net(_) => View::Nothing,
            #[cfg(test)]
            Core::Script(_) => View::Nothing,
        }
    }

    /// The world quantities its device reads. A chip reads none.
    fn reads(&self) -> &'static [Quantity] {
        match self {
            Core::Device(core) => core.reads(),
            Core::Mcu(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(_) => &[],
        }
    }

    /// The live inputs its device reads. A chip reads none.
    pub(crate) fn inputs(&self) -> &'static [&'static str] {
        match self {
            Core::Device(core) => core.inputs(),
            Core::Mcu(_) | Core::Net(_) => &[],
            #[cfg(test)]
            Core::Script(_) => &[],
        }
    }

    /// An event its device declares, at `at`. The image stays as it is.
    fn event(&mut self, env: Env<'_>, at: Time, event: Event<'_>) {
        match self {
            Core::Device(core) => core.event(env, at, event),
            Core::Mcu(_) | Core::Net(_) => unreachable!("only a device takes an event"),
            #[cfg(test)]
            Core::Script(_) => unreachable!("only a device takes an event"),
        }
    }

    /// Whether it is a station on the air: the network, and a chip with a radio, such as an
    /// ESP32-S3 built with its radio.
    pub(crate) fn radio(&self) -> bool {
        match self {
            Core::Net(_) => true,
            Core::Mcu(mcu) => mcu.radio(),
            Core::Device(_) => false,
            #[cfg(test)]
            Core::Script(core) => core.radio(),
        }
    }

    /// The channel a station listens on at its time, or `None` while its RF is off.
    fn tuned(&self) -> Option<Channel> {
        match self {
            Core::Net(net) => net.tuned(),
            Core::Mcu(mcu) => mcu.tuned(),
            Core::Device(_) => unreachable!("only a station listens"),
            #[cfg(test)]
            Core::Script(core) => core.tuned(),
        }
    }

    /// The frame a station put on the air that ended at its stop, until the landing there.
    fn aired(&self) -> Option<&AirFrame> {
        match self {
            Core::Net(net) => net.aired(),
            Core::Mcu(mcu) => mcu.aired(),
            Core::Device(_) => unreachable!("only a station airs"),
            #[cfg(test)]
            Core::Script(core) => core.aired(),
        }
    }

    /// Drops the frame its landing handed on.
    fn drop_aired(&mut self) {
        match self {
            Core::Net(net) => net.drop_aired(),
            Core::Mcu(mcu) => mcu.drop_aired(),
            Core::Device(_) => unreachable!("only a station airs"),
            #[cfg(test)]
            Core::Script(core) => core.drop_aired(),
        }
    }

    /// Another station's frame on its channel, which ended at `at`, and whether it acknowledges
    /// it.
    fn hear(&mut self, at: Time, frame: &AirFrame, signal: Heard, sender: usize) -> Ack {
        match self {
            Core::Net(net) => net.hear(at, frame, signal, sender),
            Core::Mcu(mcu) => mcu.hear(at, frame, signal),
            Core::Device(_) => unreachable!("only a station hears"),
            #[cfg(test)]
            Core::Script(core) => core.hear(at, frame),
        }
    }

    /// Whether any station acknowledged its frame that ended at `at`.
    fn acked(&mut self, at: Time, ack: Ack) {
        match self {
            Core::Net(net) => net.acked(at, ack),
            Core::Mcu(mcu) => mcu.acked(at, ack),
            Core::Device(_) => unreachable!("only a station airs"),
            #[cfg(test)]
            Core::Script(core) => core.acked(at, ack),
        }
    }
}

/// The chip of `kind`. With `radio`, the netlist has a network, and a kind with a radio is built
/// with it.
pub(crate) fn chip(part: PartId, kind: Active<'_>, radio: bool, netlist: &Netlist) -> Chip {
    match kind {
        Active::Atmega328p(mcu) => atmega328p::chip(part, mcu),
        Active::SpiReplay(replay) => spi_replay::chip(part, replay),
        Active::PulsesReplay(replay) => pulses_replay::chip(part, replay),
        Active::St7789(panel) => tft::chip::<tft::model::St7789v>(part, panel),
        Active::Ili9341(panel) => tft::chip::<tft::model::Ili9341>(part, panel),
        Active::Gc9a01(panel) => tft::chip::<tft::model::Gc9a01>(part, panel),
        Active::St77916(panel) => st77916::chip(part, panel),
        Active::SdCard(card) => {
            crate::device::sd_card::chip(part, card, crate::device::sd_card::On::Records)
        }
        Active::Ssd1306(panel) => ssd1306::chip(part, panel, ssd1306::Variant::Ssd1306),
        Active::Sh1106(panel) => ssd1306::chip(part, panel, ssd1306::Variant::Sh1106),
        Active::Hd44780I2c(panel) => hd44780_i2c::chip(part, panel),
        Active::Hd44780(panel) => hd44780::chip(part, panel, netlist),
        Active::Cst816(dev) => cst816::chip(part, dev),
        Active::Cst9217(dev) => cst9217::chip(part, dev),
        Active::Dht22(dev) => dht22::chip(part, dev),
        Active::Ds18b20(dev) => ds18b20::chip(part, dev),
        Active::HcSr501(dev) => crate::device::hc_sr501::chip(part, dev),
        Active::Bmp280(dev) => bmp280::chip(part, dev, bmp280::Variant::Bmp280),
        Active::Bme280(dev) => bmp280::chip(part, dev, bmp280::Variant::Bme280),
        Active::Mpu6050(dev) => mpu6050::chip(part, dev),
        Active::Qmi8658(dev) => qmi8658::chip(part, dev),
        Active::Axp2101(dev) => axp2101::chip(part, dev),
        Active::Ds3231(dev) => ds3231::chip(part, dev),
        Active::Neo6m(dev) => neo6m::chip(part, dev),
        Active::Hc595(dev) => hc595::chip(part, dev),
        Active::Ahct125(dev) => ahct125::chip(part, dev),
        Active::HcSr04(dev) => hc_sr04::chip(part, dev),
        Active::Max7219(dev) => max7219::chip(part, dev, netlist),
        Active::Esp32(mcu) => crate::mcu::esp32::chip(part, mcu, radio),
        Active::Esp32s3(mcu) => esp32s3::chip(part, mcu, radio),
        Active::Ws2812(chain) => ws2812::chip(part, chain),
        Active::Sg90(dev) => sg90::chip(part, dev),
        Active::QuadratureEncoder(dev) => crate::device::quadrature_encoder::chip(part, dev),
        Active::DetentKnob(dev) => crate::device::detent_knob::chip(part, dev),
        #[cfg(any(test, feature = "test-live"))]
        Active::TestLive(dev) => crate::device::test_live::chip(part, dev),
    }
}

/// Whether a chip's supply powers its outputs. It is a discrete per-chip state updated only from
/// accepted solutions, like a passive chip's state; Newton stamps it as held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SupplyGate {
    pub(crate) on: bool,
    /// Whether the chip draws from its supply while off what it draws on powering up. False at
    /// power-on. `op::settle` sets it for the rest of the run once the chip fails to start: a
    /// supply that rises over the minimum with no load and falls under the release supply with
    /// it, such as the leakage of an open switch, has no other state to settle in.
    pub(crate) loads: bool,
}

impl SupplyGate {
    /// A gate at power-on.
    pub(crate) const OFF: SupplyGate = SupplyGate {
        on: false,
        loads: false,
    };
}

/// One transition of an active chip's supply gate, off to on or back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateSwitch {
    Released,
    Powered(orbe_model::Levels),
}

/// Closes in a row, each shorter than [`SUPPLY_CYCLE_PS`], that end the run.
const SUPPLY_CYCLE_LIMIT: u32 = 16;

/// A close shorter than this counts toward [`SUPPLY_CYCLE_LIMIT`].
const SUPPLY_CYCLE_PS: u64 = 10_000_000;

/// One supply gate's closes. `off_at` is the previous close, or t = 0 before the first.
/// `open` is set when the gate turns on and cleared when it turns off. `short` is how many
/// closes in a row were shorter than [`SUPPLY_CYCLE_PS`].
#[derive(Clone, Copy, Debug)]
struct GateRun {
    off_at: Time,
    open: bool,
    short: u32,
}

/// Supply-gate cycles, one per active slot. A cycle is an off-to-on-to-off round trip. It
/// closes at the accepted step where the gate turns off, and its period runs from the previous
/// close, or from t = 0 when the gate has not closed. Sixteen closes in a row, each shorter
/// than 10 us, end the run. A longer close clears the count. The count stays on the accepted
/// step. A rejected step leaves it, and a rewind continues from the count that step holds.
#[derive(Clone, Debug)]
pub(crate) struct SupplyCycles {
    runs: Vec<GateRun>,
}

impl SupplyCycles {
    pub(crate) fn new(chips: usize) -> Self {
        Self {
            runs: vec![
                GateRun {
                    off_at: Time::ZERO,
                    open: false,
                    short: 0,
                };
                chips
            ],
        }
    }

    /// `before` is the chip state the step started from. `first` then `second` are the gate
    /// switches at `at`, in the order they were applied. `settled` is the chip state after both.
    /// `Powered` while the gate is already on is a re-apply and counts as no edge.
    pub(crate) fn note(
        &mut self,
        circuit: &Circuit,
        at: Time,
        before: &[crate::chip::State],
        first: &[(usize, GateSwitch)],
        second: &[(usize, GateSwitch)],
        settled: &[crate::chip::State],
    ) -> Option<Diagnostic> {
        if first.is_empty() && second.is_empty() {
            return None;
        }
        let mut on: Vec<bool> = circuit
            .gate_states()
            .iter()
            .map(|slot| {
                slot.is_some_and(|index| {
                    matches!(
                        before[index],
                        crate::chip::State::Supply(SupplyGate { on: true, .. })
                    )
                })
            })
            .collect();
        for &(k, switch) in first.iter().chain(second.iter()) {
            let gated = circuit
                .gate_states()
                .get(k)
                .and_then(|slot| *slot)
                .is_some();
            debug_assert!(gated, "a supply switch names a gated chip");
            if !gated || k >= self.runs.len() {
                continue;
            }
            let run = &mut self.runs[k];
            match switch {
                GateSwitch::Released => {
                    let period = at.as_ps().saturating_sub(run.off_at.as_ps());
                    let closing = on[k] && run.open;
                    if closing {
                        run.short = if period < SUPPLY_CYCLE_PS {
                            run.short + 1
                        } else {
                            0
                        };
                    }
                    run.open = false;
                    run.off_at = at;
                    on[k] = false;
                    if closing && run.short >= SUPPLY_CYCLE_LIMIT {
                        return Some(supply_cycling(circuit, k, at, period));
                    }
                }
                GateSwitch::Powered(_) => {
                    if !on[k] {
                        on[k] = true;
                        run.open = true;
                    }
                }
            }
        }
        debug_assert!(
            circuit.gate_states().iter().enumerate().all(|(k, slot)| {
                let Some(index) = *slot else {
                    return true;
                };
                let powered = matches!(
                    settled[index],
                    crate::chip::State::Supply(SupplyGate { on: true, .. })
                );
                powered == on[k]
            }),
            "supply cycle shadow diverged from the settled gates"
        );
        None
    }
}

/// Gated chip `k` and its supply net.
pub(crate) fn gated_supply(circuit: &Circuit, k: usize) -> (Ref, Ref) {
    let chip = &circuit.actives[k];
    let part_id = chip.part.expect("a gated chip is a part");
    let part = Ref::Part(circuit.netlist.part(part_id).name.clone());
    let (vcc, _) = rails(chip).expect("a gated chip has a supply");
    let net = Ref::Net(circuit.netlist.net_name(vcc).clone());
    (part, net)
}

fn supply_cycling(circuit: &Circuit, k: usize, at: Time, period_ps: u64) -> Diagnostic {
    let (part, net) = gated_supply(circuit, k);
    Diagnostic::ChipSupplyCycling {
        part,
        net,
        at,
        period_ps,
    }
}

/// A chip's supply rails: its draw's, or else its first output's. Every output shares them, or
/// drives from a level of its own over their ground alone, as a module's regulated output does:
/// an output whose `vcc` is its `gnd`.
fn rails(chip: &Chip) -> Option<(NetId, NetId)> {
    let (vcc, gnd) = chip
        .draw
        .or_else(|| chip.outputs.first().map(|output| (output.vcc, output.gnd)))?;
    debug_assert!(
        chip.outputs.iter().all(|other| {
            (other.vcc, other.gnd) == (vcc, gnd) || (other.vcc == gnd && other.gnd == gnd)
        }),
        "a chip's outputs share its rails, or sit over its ground alone"
    );
    Some((vcc, gnd))
}

/// The watch whose level is [`SupplyGate::on`] for a chip with outputs or a draw and a minimum supply,
/// from its rails' `V(VCC) - V(GND)`: high once that rises to the minimum, as [`Watch::supply`]
/// reads it, low once it falls below the release supply. `None` for a chip that drives at any
/// supply.
pub(crate) fn supply_watch(chip: &Chip) -> Option<Watch> {
    let min = chip.core.min_supply_v()?;
    let (vcc, gnd) = rails(chip)?;
    let release = chip.core.release_supply_v().unwrap_or(min);
    debug_assert!(release <= min, "a chip releases at or below its minimum");
    Some(Watch::supply(vcc, gnd, min, release))
}

/// The drops are sources, so they scale. A device's draw is linearised at `x`, the iterate:
/// its current there, and its slope as a conductance. A chip whose supply `gate` is off stamps
/// no output stage: its [`Core::drive`] image stays, and the pins are released.
// Newton stamps every chip on every iteration, and its second caller, a reader of currents, would
// keep it out of line there.
#[inline(always)]
pub(crate) fn stamp(
    chip: &Chip,
    core: &Core,
    gate: Option<SupplyGate>,
    sys: &mut System,
    x: &Solution,
    source_scale: f64,
    at: Time,
) {
    let released = gate.is_some_and(|gate| !gate.on);
    let drive = core.drive();
    debug_assert_eq!(drive.len(), chip.outputs.len());
    if let Some(supply) = &chip.supply {
        sys.conductance(supply.vcc, supply.gnd, supply.conductance(core, at));
        if !released {
            supply.stamp_held(core.held_level(), sys, x);
            for (lane, share) in core.lows().into_iter().enumerate() {
                for (a, b, siemens) in held_low(chip, core, lane) {
                    sys.conductance(a, b, share * siemens);
                }
            }
        }
    }
    if let Some((vcc, gnd)) = chip.draw {
        let volts = x.voltage(vcc) - x.voltage(gnd);
        let draw = core.gated_draw(gate);
        let (amps, slope) = draw.at(volts);
        sys.conductance(vcc, gnd, slope);
        sys.current(vcc, gnd, amps - slope * volts);
    }
    let pulled_down = core.pulled_down();
    debug_assert!(pulled_down.is_empty() || pulled_down.len() == chip.outputs.len());
    for (n, (output, drive)) in chip.outputs.iter().zip(drive).enumerate() {
        if let Some(ohm) = output.leakage {
            sys.conductance(output.pin, output.vcc, 1.0 / ohm);
            sys.conductance(output.pin, output.gnd, 1.0 / ohm);
        }
        if released {
            continue;
        }
        if let Some(ohm) = output.pull_down
            && pulled_down.get(n) == Some(&true)
        {
            debug_assert!(
                matches!(drive, Drive::PullUp | Drive::Off),
                "only a pin that does not drive pulls down"
            );
            sys.conductance(output.pin, output.gnd, 1.0 / ohm);
        }
        match drive {
            Drive::High => {
                let g = 1.0 / core.weakened(n, output.high.resistance);
                sys.conductance(output.pin, output.vcc, g);
                sys.current(output.pin, output.vcc, output.high.drop * g * source_scale);
            }
            Drive::Low => {
                let g = 1.0 / core.weakened(n, output.low.resistance);
                sys.conductance(output.pin, output.gnd, g);
                sys.current(output.gnd, output.pin, output.low.drop * g * source_scale);
            }
            Drive::PullUp => {
                let ohm = if core.pulls_up_strong(n) {
                    output
                        .strong_pull_up
                        .expect("a strong pull-up drive on a pin that has one")
                } else {
                    output
                        .pull_up
                        .expect("a pull-up drive on a pin that has one")
                };
                sys.conductance(output.pin, output.vcc, 1.0 / ohm);
            }
            Drive::Off => {}
        }
    }
}

/// What `chip`'s supply draws while line `lane` of its I2C bus of records is low, as
/// [`Supply::lows`] says: each conductance, in siemens, and the nets it runs between.
#[inline(always)]
pub(crate) fn held_low(
    chip: &Chip,
    core: &Core,
    lane: usize,
) -> impl Iterator<Item = (NetId, NetId, f64)> {
    let low = (chip.supply.as_ref()).and_then(|supply| supply.lows[lane].as_ref());
    // A pad that pulls its line low itself draws as the circuit has it.
    let low = low.filter(|low| core.drive()[low.output] != Drive::Low);
    let changes = low.map(|low| &low.own[usize::from(core.drive()[low.output] == Drive::PullUp)]);
    changes
        .into_iter()
        .flat_map(|changes| changes.iter().copied())
}

/// `ohms`, the resistance of a stage, with its strength halved `times` times.
fn halved(ohms: f64, times: u8) -> f64 {
    ohms * f64::from(1u32 << times)
}

/// Whether a chip's [`Draw`] stamps the same current and slope at `after` as at `before`
/// (above `holds_above_v` or at/below 0 V), or stayed within Newton's tolerance and current
/// mismatch bound inside the fade ramp, and the LED loads on its held lines did too.
pub(crate) fn draw_settled(
    chip: &Chip,
    core: &Core,
    gate: Option<SupplyGate>,
    before: &Solution,
    after: &Solution,
) -> bool {
    let released = gate.is_some_and(|gate| !gate.on);
    if let Some(supply) = &chip.supply
        && !released
        && !supply.held_settled(core.held_level(), before, after)
    {
        return false;
    }
    let Some((vcc, gnd)) = chip.draw else {
        return true;
    };
    let draw = core.gated_draw(gate);
    if draw.amps == 0.0 {
        return true;
    }
    let old_v = before.voltage(vcc) - before.voltage(gnd);
    let new_v = after.voltage(vcc) - after.voltage(gnd);
    if (old_v >= draw.holds_above_v && new_v >= draw.holds_above_v)
        || (old_v <= 0.0 && new_v <= 0.0)
    {
        return true;
    }
    if (new_v - old_v).abs()
        > crate::newton::RELTOL * old_v.abs().max(new_v.abs()) + crate::newton::VNTOL
    {
        return false;
    }
    let (old_i, old_g) = draw.at(old_v);
    let (new_i, new_g) = draw.at(new_v);
    let linear = old_i + old_g * (new_v - old_v);
    let i_scale = linear.abs().max(new_i.abs());
    let g_scale = old_g.abs().max(new_g.abs());
    (linear - new_i).abs() <= 1e-11 * i_scale + 1e-15
        && (new_g - old_g).abs() <= 1e-5 * g_scale + 1e-12
}

/// Everything of a core the circuit stamps.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Image {
    drive: Vec<Drive>,
    pulled_down: Vec<bool>,
    strong_pull_up: Vec<bool>,
    weaker: Vec<u8>,
    draw: Draw,
    load: u8,
    held: [f64; 2],
    lows: [f64; 2],
}

impl Image {
    fn of(core: &Core) -> Image {
        Image {
            drive: core.drive().to_vec(),
            pulled_down: core.pulled_down().to_vec(),
            strong_pull_up: core.strong_pull_up().to_vec(),
            weaker: core.weaker().to_vec(),
            draw: core.draw(),
            load: core.load(),
            held: core.held_level(),
            lows: core.lows(),
        }
    }

    /// Whether `core` has this image.
    fn is(&self, core: &Core) -> bool {
        self.drive == core.drive()
            && self.pulled_down == core.pulled_down()
            && self.strong_pull_up == core.strong_pull_up()
            && self.weaker == core.weaker()
            && self.draw == core.draw()
            && self.load == core.load()
            && self.held == core.held_level()
            && self.lows == core.lows()
    }
}

/// What [`route::Routing::check`] found of the records that ended on one solution, so a record
/// like one of them there is not checked again. Its warnings are out by then.
pub(crate) type Checks = Vec<(usize, Record, route::Checked)>;

/// Every active chip's core in the loop. `committed` is in force: every solve stamps its image.
/// `ahead` is each committed core run on with the same inputs, never behind the accepted time.
pub(crate) struct Actives {
    committed: Vec<Core>,
    ahead: Vec<Ahead>,
    /// What landings delivered since the last `deliver`, in no order.
    staged: Staging,
    /// Each USART, chips in part order, then each chip's in its core's order: the part's name
    /// and the USART's. A `SerialByte`'s `usart` indexes this.
    usarts: Vec<(Name, &'static str)>,
    /// The name of each part whose core has a TWI, in part order. An `I2cRow`'s `twi` indexes
    /// this.
    twis: Vec<Name>,
    /// The name of each part whose core sends records, in part order. A `LinkRow`'s `sender`
    /// indexes this.
    senders: Vec<Name>,
    /// Whether a chip sends records of its own, or relays what its line brings as records
    /// whoever drives it.
    links: bool,
    /// Every part that takes `Pulses` records, each after the part that feeds it.
    chain: Vec<ChainPart>,
    /// Whether a part of the chain read a `Pulses` record in part, whose sender still sends it.
    partial: bool,
    /// The nets the levels on the chain's lines of records are read against, and where each
    /// stood when the chain last handed on.
    rails: Vec<(NetId, f64)>,
    /// The name of each display part, in part order. A `Rectangle`'s `part` indexes this.
    displays: Vec<Name>,
    /// The name of each LED chain, in part order. A latch's `part` indexes this.
    leds: Vec<Name>,
    /// The name of each shaft, in part order.
    horns: Vec<Name>,
    /// Precomputed net incidence and targets for checking `Pulses` and `Spi` records at landing.
    routing: route::Routing,
    /// The first record-routing fault reached, which ends the run at its landing.
    routing_fault: Option<(Time, Diagnostic)>,
    /// The first warning of each code a record's level gave each taker's input, for each level.
    link_levels: BTreeMap<(route::TakerLevel, &'static str), Diagnostic>,
    /// The solution and the watch levels at the last landing, which the levels of a `Pulses`
    /// record still in flight when the run ends are read on. Kept only when a record line has
    /// takers with levels.
    landed: Option<(Solution, Levels)>,
    /// When the `CS` of each of `routing`'s framed SPI targets last changed, `None` before it did.
    cs_moved: Vec<Option<route::CsMove>>,
    /// The stations on the air, or `None` when no core is one.
    air: Option<Air>,
    /// Whether `near_horizon` keeps every core at each step within one step limit of a call's
    /// target before any runs ahead, wherever its copy has run.
    #[cfg(test)]
    pub(crate) keep_every: bool,
}

/// How many snapshots a chip's copy takes per `max_step` it runs in a near-horizon step. A
/// near-horizon step at `at` runs a copy no further than `max_step` past `at`, and a core not
/// committed there was last committed no more than `max_step` before `at`. So between commits
/// a copy takes at most twice this many.
const SNAPSHOTS_PER_STEP: u64 = 4;

/// The highs one record a part of the chain passed on puts on a pin that takes it.
pub(crate) struct PassedHighs {
    pub(crate) pin: Ref,
    /// The volts there while it is high, and its part's supply, both over its part's ground.
    pub(crate) volts: f64,
    pub(crate) supply: f64,
    /// When the first starts and the last ends.
    pub(crate) first: Time,
    pub(crate) last: Time,
    /// How long they last together.
    pub(crate) width_ps: u64,
}

impl PassedHighs {
    /// The highs of `record` on a line it found high since `stood`, when that is some: when each
    /// starts and ends. A level a train splits in two is one high.
    fn spans(record: &Record, stood: Option<Time>) -> Vec<(Time, Time)> {
        let RecordKind::Pulses { pulses, .. } = &record.kind else {
            return Vec::new();
        };
        let mut spans: Vec<(Time, Time)> =
            (stood.iter()).map(|&since| (since, record.start)).collect();
        let mut at = record.start;
        for &(level, ps) in pulses.pulses.iter() {
            let next = Time::from_ps(at.as_ps() + ps);
            match spans.last_mut() {
                Some(last) if level && last.1 == at => last.1 = next,
                _ if level => spans.push((at, next)),
                _ => {}
            }
            at = next;
        }
        spans
    }
}

/// How a part of the chain takes a record.
#[derive(Clone, Copy)]
enum Taking {
    /// The whole record, which has ended.
    Whole,
    /// What was sent by this time of a record its sender is still sending.
    Part(Time),
    /// The whole record, on the committed core, where the run ends.
    Last,
}

/// A part that takes `Pulses` records.
#[derive(Clone, Copy)]
struct ChainPart {
    slot: usize,
    /// Its supply watch, in the circuit's order, when it has one.
    supply: Option<usize>,
}

/// How far a supply of the chain moves, in volts, before its parts hand on what they passed at
/// the level it had. A rating reads a 5 V pin to 3 digits, which is this much.
const RAIL_MOVE_V: f64 = 0.01;

/// How far past a commit [`Core::settle_held`] looks for the chip's next stop, in ps. A bus of
/// shift registers moves its latch pin around each burst, so within a frame the next stop but
/// one is tens of microseconds away, or under a millisecond at the SPI's slowest clock. A chip
/// that sends no byte over the look draws nothing up to its next stop, so the copy never runs
/// through a sketch's wait between frames.
const HELD_LOOK_PS: u64 = 2_000_000_000;

struct Ahead {
    core: Core,
    reach: Reach,
    delivered: Delivered,
    /// Where the committed core is: the time of the last commit, or t = 0.
    kept: Time,
    /// A chip's copy as it stood at times after `kept`, oldest first, each with its time. A
    /// commit behind where the copy reached runs from the latest one at or before it, not from
    /// `kept`. A commit drops them: after an input they hold another run, and after a commit
    /// behind the copy a run from one before the commit is the same run, only longer.
    snapshots: Vec<(Time, Core)>,
    /// Dropped snapshots, kept for their buffers.
    spares: Vec<Core>,
    /// The core a commit behind the copy runs to the commit on, kept for its buffers and the
    /// instructions it decoded. Snapshots and the committed core never run, so they decode none.
    runner: Option<Core>,
    /// The looks at where a chip's CPUs stand, while someone asks where its time goes.
    looks: Option<Box<Looks>>,
    /// How far, in ps, rewinds threw away a run the copy had done: from the commit it runs
    /// again from to where it had reached. A commit behind the copy adds what it runs again:
    /// from the snapshot or commit it starts at to the commit.
    #[cfg(test)]
    discarded: u64,
}

/// A delivered byte, the end of its stop bit, and how many bytes its chip staged before it.
struct Staged {
    end: Time,
    byte: SerialByte,
    seq: u64,
}

/// A delivered TWI phase and its end, which orders it.
struct StagedPhase {
    end: Time,
    row: I2cRow,
}

#[derive(Default)]
struct Staging {
    bytes: Vec<Staged>,
    phases: Vec<StagedPhase>,
    records: Vec<LinkRow>,
    rows: Vec<Rectangle>,
    /// The highs the parts of the chain passed on.
    highs: Vec<PassedHighs>,
    /// The network's rows, in the order it made them.
    net: Vec<HeldRow>,
}

/// Every byte of one chip whose stop bit ended at or before `through` was staged, once, and
/// so was every TWI phase that ended by then.
///
/// `through` moves only forward. A commit delivers through the step it accepts. The session
/// delivers through the last accepted step, or through `now` when a declared input holds the
/// landing there, or through where it delivered last when that is later: a restart that flips
/// again after a call ran its edges on full physics holds a step before it. A byte whose stop ends on that landing is already queued, and the input
/// does not rewrite it, so the later accept finds `through` already there and delivers it once.
/// Nothing accepted is undone, so a staged byte comes only from history the copy has reached.
/// A re-solve after an input can move steps and watch flips anywhere after the accepted step.
/// A byte past the held landing is not delivered yet.
///
/// A byte is staged only when its end is in `(through, to]`, and `through` then becomes `to`,
/// so none is staged twice. `to` is never before `through`, because each delivery is through
/// the step being accepted or the last accepted one, and neither moves back. A byte leaves a
/// core only here, and one at or below `through` was staged from the copy that held it then. The committed core is the copy
/// as it was delivered at its commit. A rewind, a restart's input and a live input all go to a
/// time after the accepted step, so the core runs again from its commit on the accepted inputs
/// and sends the same bytes up to `through`, which are dropped. A twin was delivered through
/// its time by its commit and has not run, and an input ends no frame, so an input on a twin
/// delivers nothing. A stop and a run that idles after its last byte are the session's
/// delivery through the accepted step, which every copy has done.
///
/// A phase can end on an input, at the time the input lands, which a delivery may already have
/// passed: a STOP ends on the SDA rise the TWI reads. So a phase is staged by its count, not its
/// end. `phases` is how many were staged. Every run of a core numbers its phases from its
/// commit, as the first run did, so a phase run again has the count it was staged with.
///
/// Every record that ended at or before `records` was staged, once. Only a commit moves
/// `records`, to the commit's time, and drains each record that ended by then from the copy it
/// commits. A record's end is a stop of its sender, and every stop lands and commits its core,
/// so a record is staged in the landing at its end, by the commit that also hands it to its
/// receivers. The committed core then holds no record, and a run again from it makes only
/// records after its commit.
///
/// A display row is made at or before the landing that commits it, and that commit stages it
/// with its own time. So the committed core holds no row.
///
/// The network makes its rows as it runs, and is delivered as a USART is. `through` is `None`
/// until the first delivery, so a row at t = 0 is kept. After that a row is staged only when
/// its time is past `through` and at or before `to`. Its run makes the same rows again after a
/// rewind, and one at or before `through` was staged from the copy that made it first. A row
/// made at a landing has the landing's time, which is past every delivery. A live publish can
/// make a row at a time already delivered; that row is staged from the copy run ahead before
/// the next delivery, which would drop it. The committed copy keeps its own, so a rewind makes
/// the row again and that later delivery drops the copy.
struct Delivered {
    /// `None` until the first delivery. A USART byte still starts from t = 0.
    through: Option<Time>,
    /// The index in `Actives::usarts` of the chip's first USART.
    usart: u16,
    /// The index in `Actives::twis` of the chip's TWI. A chip with none delivers no phase.
    twi: u16,
    phases: u64,
    /// How many bytes it staged, which orders bytes that end at one time on one USART.
    bytes: u64,
    records: Time,
    /// The index in `Actives::senders` of the chip. A chip with none sends no record.
    sender: u16,
    /// The index in `Actives::displays` of the chip. A chip that is no display makes no row.
    display: u16,
}

impl Delivered {
    fn deliver(&mut self, core: &mut Core, to: Time, staged: &mut Staging) {
        let (through, usart, twi) = (self.through, self.usart, self.twi);
        let byte_through = through.unwrap_or(Time::ZERO);
        let staged_phases = &mut self.phases;
        let staged_bytes = &mut self.bytes;
        let Staging {
            bytes, phases, net, ..
        } = staged;
        core.deliver(
            to,
            |frame| {
                if frame.end > byte_through {
                    bytes.push(Staged {
                        end: frame.end,
                        byte: SerialByte {
                            at: frame.start,
                            usart: usart + u16::from(frame.usart),
                            byte: frame.byte,
                        },
                        seq: *staged_bytes,
                    });
                    *staged_bytes += 1;
                }
            },
            |phase| {
                if phase.count >= *staged_phases {
                    *staged_phases = phase.count + 1;
                    phases.push(StagedPhase {
                        end: phase.end,
                        row: I2cRow {
                            at: phase.start,
                            twi,
                            phase: phase.phase,
                        },
                    });
                }
            },
            |held| {
                if through.is_none_or(|through| held.row.at > through) {
                    net.push(held);
                }
            },
        );
        debug_assert!(
            through.is_none_or(|through| through <= to),
            "a delivery never goes back"
        );
        self.through = Some(to);
    }

    /// Stages what `core` sent through `at` and drops it from `core`, which commits there. A
    /// change to the network commits at the last accepted step, and a declared input can have the
    /// last delivery past it. The network then makes those rows again and stages none of them.
    fn commit(&mut self, core: &mut Core, at: Time, staged: &mut Staging) {
        let to = self.through.map_or(at, |through| through.max(at));
        self.deliver(core, to, staged);
        self.take_records(core, at, staged);
        self.take_rows(core, at, staged);
    }

    /// Stages each record the copy holds that ended at or before `to`, drops it from the copy,
    /// and moves `records` to `to`. Only `Delivered::commit` calls this, never the session's
    /// delivery.
    fn take_records(&mut self, core: &mut Core, to: Time, staged: &mut Staging) {
        let (after, sender) = (self.records, self.sender);
        core.drain_records(to, |record| {
            debug_assert!(record.end > after, "a record is staged once");
            staged.records.push(LinkRow { sender, record });
        });
        debug_assert!(after <= to, "a record cursor never goes back");
        self.records = to;
    }

    /// Stages each display row the copy made, each at its own time, at or before `at`, and drops
    /// it from the copy. Only `Delivered::commit` calls this.
    fn take_rows(&self, core: &mut Core, at: Time, staged: &mut Staging) {
        let part = self.display;
        core.drain_rows(|made, row| {
            debug_assert!(made <= at, "a row is made by the landing that commits it");
            staged.rows.push(Rectangle {
                at: made,
                part,
                x0: row.x0,
                y0: row.y0,
                x1: row.x1,
                y1: row.y1,
                bytes: row.bytes,
                hash: row.hash,
            });
        });
    }
}

#[derive(Clone, Copy)]
enum Reach {
    /// Everything up to here is done.
    Done(Time),
    /// Everything before its stop is done, and the stop is not yet landed.
    Stopped(Stop),
    /// Everything up to here is done, and the copy equals the committed core: `commit` made it
    /// here and nothing has run or changed either since. Running the copy leaves this state.
    Twin(Time),
}

impl Ahead {
    /// The frame whose end at `at` the copy stopped on.
    fn frame_stopped_at(&self, at: Time) -> Option<&AirFrame> {
        match self.reach {
            Reach::Stopped(stop) if stop.at == at && stop.record => self.core.aired(),
            _ => None,
        }
    }

    /// Puts the copy at `at` with everything there done but the stop's sample and inputs. A
    /// copy that ran past `at` runs again from the committed core.
    fn rewind(&mut self, env: Env<'_>, committed: &Core, at: Time) {
        let reached = match self.reach {
            Reach::Done(reached) | Reach::Twin(reached) => reached,
            Reach::Stopped(stop) => stop.at,
        };
        if reached > at {
            #[cfg(test)]
            {
                self.discarded += reached.as_ps() - self.kept.as_ps();
            }
            self.core.clone_from(committed);
            let early = self.core.run_until(env, at);
            assert_eq!(early, None, "a core stopped where its copy did not");
            if let Some(looks) = &mut self.looks {
                looks.again_from(at);
            }
        }
        self.reach = Reach::Done(at);
    }

    /// Puts the copy back on the committed core, to run again from there.
    fn start_again(&mut self, committed: &Core) {
        self.core.clone_from(committed);
        self.reach = Reach::Twin(self.kept);
        self.drop_snapshots();
        if let Some(looks) = &mut self.looks {
            looks.again_from(self.kept);
        }
    }

    /// Looks at where a chip's CPUs stand from `now` on. A copy that ran past its commit runs
    /// again to where it had reached, now with the looks.
    fn look(&mut self, env: Env<'_>, committed: &Core, now: Time) {
        if !matches!(self.core, Core::Mcu(_)) {
            return;
        }
        let reached = match self.reach {
            Reach::Done(at) | Reach::Twin(at) => at,
            Reach::Stopped(stop) => stop.at,
        };
        self.looks = Some(Box::new(Looks::new(now)));
        self.start_again(committed);
        self.run_to(env, reached);
    }

    /// Delivers the copy's bytes, phases and records through its time and commits it, so no
    /// later copy of either core carries what it delivered.
    fn commit(&mut self, committed: &mut Core, staged: &mut Staging) {
        let Reach::Done(at) = self.reach else {
            panic!("a copy commits only where it was rewound");
        };
        self.delivered.commit(&mut self.core, at, staged);
        self.core.settle_held(at);
        committed.clone_from(&self.core);
        self.reach = Reach::Twin(at);
        self.kept = at;
        self.drop_snapshots();
    }

    /// After a commit at `at`, with every answer in, sets [`Core::lows`] to the shares up to the
    /// chip's next stop, to which its copy runs on now. So the pull-ups' rail loses what the lows
    /// of that stretch take in all, at one level. A bus with no stop within [`HELD_LOOK_PS`]
    /// stands still, as `SCL` held low after a byte does, or runs a slow clock, and the second
    /// half of the look gives its shares. Returns whether they changed.
    fn settle_lows(&mut self, env: Env<'_>, committed: &mut Core, at: Time) -> bool {
        let mut lows = [0.0; 2];
        if matches!(&self.core, Core::Mcu(mcu) if mcu.i2c_open()) {
            let past = |ps| Time::from_ps(at.as_ps().saturating_add(ps));
            let to = self.run_to(env, past(HELD_LOOK_PS));
            let from = match self.reach {
                Reach::Stopped(_) => at,
                _ => past(HELD_LOOK_PS / 2),
            };
            if let Core::Mcu(mcu) = &self.core {
                lows = mcu.i2c_lows(from, to);
            }
        }
        let before = committed.lows();
        for core in [committed, &mut self.core] {
            if let Core::Mcu(mcu) = core {
                mcu.set_lows(lows);
            }
        }
        lows != before
    }

    fn drop_snapshots(&mut self) {
        self.spares
            .extend(self.snapshots.drain(..).map(|(_, core)| core));
    }

    /// Its watches' levels from `at` on, after the landing at `at`, then committed. A twin of
    /// the committed core takes them on both cores, which leaves the state a fresh copy would.
    fn input(
        &mut self,
        env: Env<'_>,
        committed: &mut Core,
        at: Time,
        levels: &[bool],
        staged: &mut Staging,
    ) {
        if !matches!(self.reach, Reach::Twin(twin) if twin == at) {
            self.rewind(env, committed, at);
            self.core.input(env, at, levels);
            assert_eq!(
                (
                    self.core.drive(),
                    self.core.pulled_down(),
                    self.core.strong_pull_up(),
                    self.core.weaker(),
                ),
                (
                    committed.drive(),
                    committed.pulled_down(),
                    committed.strong_pull_up(),
                    committed.weaker(),
                ),
                "an input on the held solve never changes an image"
            );
            self.commit(committed, staged);
            return;
        }
        committed.input(env, at, levels);
        assert_eq!(
            (
                committed.drive(),
                committed.pulled_down(),
                committed.strong_pull_up(),
                committed.weaker(),
            ),
            (
                self.core.drive(),
                self.core.pulled_down(),
                self.core.strong_pull_up(),
                self.core.weaker(),
            ),
            "an input on the held solve never changes an image"
        );
        self.core.input(env, at, levels);
    }

    /// Commits the copy at `at`. A chip's copy that ran past `at` keeps its run, since it is
    /// the committed core run on with no input since, and a run split at any limit is the same
    /// run. The commit is run to `at` on the runner instead, from the latest snapshot at or
    /// before `at`, or else from the committed core. `Delivered` stages each byte and phase
    /// once. The copy holds no record that ended by `at`, because a record ends at a stop of
    /// its sender, which lands and commits it. A device's copy runs
    /// again from its last commit, because its display rows carry no time to drop them by.
    fn keep(&mut self, env: Env<'_>, committed: &mut Core, at: Time, staged: &mut Staging) {
        if !matches!(self.core, Core::Mcu(_)) || !self.has_done_past(at) {
            self.rewind(env, committed, at);
            self.commit(committed, staged);
            return;
        }
        let latest = self.snapshots.iter().rposition(|&(made, _)| made <= at);
        #[cfg(test)]
        {
            let from = latest.map_or(self.kept, |latest| self.snapshots[latest].0);
            self.discarded += at.as_ps() - from.as_ps();
        }
        let from = latest.map_or(&*committed, |latest| &self.snapshots[latest].1);
        let runner = match &mut self.runner {
            Some(runner) => {
                runner.clone_from(from);
                runner
            }
            None => self.runner.insert(from.clone()),
        };
        let early = runner.run_until(env, at);
        assert_eq!(early, None, "a core stopped where its copy did not");
        #[cfg(debug_assertions)]
        {
            let mut exact = committed.clone();
            let early = exact.run_until(env, at);
            assert_eq!(early, None, "a core stopped where its copy did not");
            let (Core::Mcu(runner), Core::Mcu(exact)) = (&*runner, &exact) else {
                unreachable!("only a chip's commit runs from a snapshot");
            };
            assert!(
                runner.same_run(exact),
                "a commit from a snapshot is the run from the last commit"
            );
        }
        self.delivered.commit(runner, at, staged);
        runner.settle_held(at);
        committed.clone_from(runner);
        self.kept = at;
        self.drop_snapshots();
    }

    /// Runs the copy to `limit` as [`Ahead::run_to`] does, in pieces of at most `every` ps for
    /// a chip, and keeps a snapshot of the copy every `every` ps after its last commit, so a
    /// later commit behind the copy runs from near it.
    fn run_snapshotted(&mut self, env: Env<'_>, limit: Time, every: u64) -> Time {
        if !matches!(self.core, Core::Mcu(_)) || every == 0 {
            return self.run_to(env, limit);
        }
        while let Reach::Done(reached) | Reach::Twin(reached) = self.reach
            && reached < limit
        {
            let last = self.snapshots.last().map_or(self.kept, |&(made, _)| made);
            let due = Time::from_ps(last.as_ps().saturating_add(every));
            if reached < due {
                self.run_to(env, due.min(limit));
                continue;
            }
            let snapshot = match self.spares.pop() {
                Some(mut spare) => {
                    spare.clone_from(&self.core);
                    spare
                }
                None => self.core.clone(),
            };
            self.snapshots.push((reached, snapshot));
        }
        self.run_to(env, limit)
    }

    /// Runs the copy on to `limit` from where it reached, if it has not. Returns its stop, or
    /// `limit` when it has none by then.
    #[inline]
    fn run_to(&mut self, env: Env<'_>, limit: Time) -> Time {
        if let Reach::Done(reached) | Reach::Twin(reached) = self.reach
            && reached < limit
        {
            let stop = match &mut self.looks {
                None => self.core.run_until(env, limit),
                Some(looks) => {
                    looks.keep(self.kept);
                    looks.run_until(&mut self.core, env, reached, limit)
                }
            };
            self.reach = match stop {
                Some(stop) => {
                    assert!(
                        stop.at > reached,
                        "a core stops only after where it reached: stop {:?} <= reached {:?}",
                        stop.at,
                        reached
                    );
                    Reach::Stopped(stop)
                }
                None => Reach::Done(limit),
            };
        }
        match self.reach {
            Reach::Stopped(stop) => stop.at,
            Reach::Done(_) | Reach::Twin(_) => limit,
        }
    }

    /// Whether the copy has run past `at`.
    fn has_done_past(&self, at: Time) -> bool {
        match self.reach {
            Reach::Done(reached) | Reach::Twin(reached) => reached > at,
            Reach::Stopped(stop) => stop.at > at,
        }
    }

    /// Whether the copy has done everything up to `at`. A copy stopped at `at` has already
    /// queued what ends there. The stop's sample and inputs land later and do not change it.
    fn has_done(&self, at: Time) -> bool {
        match self.reach {
            Reach::Done(reached) | Reach::Twin(reached) => reached >= at,
            Reach::Stopped(stop) => stop.at >= at,
        }
    }
}

impl Actives {
    /// The power-on cores after operating-point settle, given their levels at t = 0.
    pub(crate) fn new(circuit: &Circuit, cores: Vec<Core>, levels: &Levels) -> Actives {
        let mut usarts = Vec::new();
        let mut twis = Vec::new();
        let mut senders = Vec::new();
        let mut links = false;
        let mut displays = Vec::new();
        let mut leds = Vec::new();
        let mut horns = Vec::new();
        let committed: Vec<Core> = cores
            .into_iter()
            .enumerate()
            .map(|(k, mut core)| {
                let drive = core.drive().to_vec();
                let pulled_down = core.pulled_down().to_vec();
                let strong_pull_up = core.strong_pull_up().to_vec();
                let weaker = core.weaker().to_vec();
                core.input(
                    env(circuit, k),
                    Time::ZERO,
                    levels.of(circuit.active_watches(k)),
                );
                assert_eq!(
                    (
                        core.drive(),
                        core.pulled_down(),
                        core.strong_pull_up(),
                        core.weaker()
                    ),
                    (
                        &drive[..],
                        &pulled_down[..],
                        &strong_pull_up[..],
                        &weaker[..]
                    ),
                    "the power-on input never changes an image"
                );
                core
            })
            .collect();
        let ahead = committed
            .iter()
            .zip(&circuit.actives)
            .map(|(core, chip)| {
                let delivered = Delivered {
                    through: None,
                    usart: u16::try_from(usarts.len()).expect("a run has few USARTs"),
                    twi: u16::try_from(twis.len()).expect("a run has few TWIs"),
                    phases: 0,
                    bytes: 0,
                    records: Time::ZERO,
                    sender: u16::try_from(senders.len()).expect("a run has few senders"),
                    display: u16::try_from(displays.len()).expect("a run has few displays"),
                };
                for &usart in chip.usarts {
                    usarts.push((name(circuit, chip), usart));
                }
                if chip.twi {
                    twis.push(name(circuit, chip));
                }
                if chip.sends {
                    senders.push(name(circuit, chip));
                    links |= chip.takes.pulses.is_none();
                }
                match core.shows() {
                    Shows::Screen { .. } => displays.push(name(circuit, chip)),
                    Shows::Leds { .. } => leds.push(name(circuit, chip)),
                    Shows::Angle => horns.push(name(circuit, chip)),
                    Shows::Nothing => {}
                }
                Ahead {
                    core: core.clone(),
                    reach: Reach::Done(Time::ZERO),
                    delivered,
                    kept: Time::ZERO,
                    snapshots: Vec::new(),
                    spares: Vec::new(),
                    runner: None,
                    looks: None,
                    #[cfg(test)]
                    discarded: 0,
                }
            })
            .collect();
        let routing = route::Routing::new(circuit, !senders.is_empty());
        let air = Air::new(&committed);
        let mut on_records = BTreeSet::new();
        let chain = (route::pulse_chain(&circuit.netlist, &circuit.actives).into_iter())
            .map(|link| {
                links |= link.carries;
                if link.carries || link.linked {
                    on_records.extend(circuit.actives[link.slot].part);
                }
                let own = match circuit.actives[link.slot].takes.levels {
                    Some(InputLevels {
                        floor: Floor::Watch(own),
                        ..
                    }) => Some(circuit.active_watches(link.slot).start + own),
                    _ => None,
                };
                ChainPart {
                    slot: link.slot,
                    supply: own,
                }
            })
            .collect();
        let rails = (routing.rails(&on_records).into_iter())
            .map(|net| (net, 0.0))
            .collect();
        Actives {
            committed,
            ahead,
            staged: Staging::default(),
            usarts,
            twis,
            senders,
            links,
            chain,
            partial: false,
            rails,
            displays,
            leds,
            horns,
            routing_fault: None,
            link_levels: BTreeMap::new(),
            landed: None,
            cs_moved: routing.cs_still(),
            routing,
            air,
            #[cfg(test)]
            keep_every: false,
        }
    }

    /// The power-on cores, for the operating point that comes before `new`.
    pub(crate) fn power_on(circuit: &Circuit) -> Vec<Core> {
        circuit
            .actives
            .iter()
            .map(|chip| chip.core.clone())
            .collect()
    }

    pub(crate) fn usarts(&self) -> &[(Name, &'static str)] {
        &self.usarts
    }

    pub(crate) fn twis(&self) -> &[Name] {
        &self.twis
    }

    pub(crate) fn senders(&self) -> &[Name] {
        &self.senders
    }

    /// Whether the run can send any record.
    pub(crate) fn links(&self) -> bool {
        self.links
    }

    pub(crate) fn cores(&self) -> &[Core] {
        &self.committed
    }

    /// The least [`orbe_model::Device::margin`] on `x` of each core that tracks its supply, as
    /// it stands at its last landing, which for such a core is the accepted step. Infinite when
    /// none holds anything. A step lands where this reaches 0.
    pub(crate) fn margin(&self, circuit: &Circuit, x: &Solution) -> f64 {
        let mut least = f64::INFINITY;
        for (core, chip) in self.committed.iter().zip(&circuit.actives) {
            if !core.tracks_supply() {
                continue;
            }
            let mut volts = [0.0; 8];
            let Some(volts) = volts.get_mut(..chip.samples.len()) else {
                let volts: Vec<f64> = chip.samples.iter().map(|s| s.at(x)).collect();
                least = least.min(core.margin(&volts));
                continue;
            };
            for (volt, signal) in volts.iter_mut().zip(&chip.samples) {
                *volt = signal.at(x);
            }
            least = least.min(core.margin(volts));
        }
        least
    }

    /// When active chip `k`'s firmware first read output `output`'s pin since its drive last
    /// turned off. It asks the copy run ahead, which is never behind the accepted time: a
    /// landing commits only a core that stops there, so the committed core of a chip that
    /// polls a pin without changing a drive can sit far back. The copy is past no change of
    /// its image but at most the one at its stop, so the stretch it names is the one that
    /// holds the accepted time whenever the committed drive there is off.
    pub(crate) fn read(&self, k: usize, output: usize) -> Option<Time> {
        self.ahead[k].core.read(output)
    }

    /// Which of its samples active chip `k`'s firmware reads at `at`, bit `n` for sample `n`,
    /// asked before the landing there. None for a chip that does not stop there to sample.
    pub(crate) fn sampling(&self, k: usize, at: Time) -> u32 {
        let ahead = &self.ahead[k];
        match (ahead.reach, &ahead.core) {
            (Reach::Stopped(stop), Core::Mcu(mcu)) if stop.at == at && stop.sample => {
                mcu.sampling()
            }
            _ => 0,
        }
    }

    pub(crate) fn displays(&self) -> &[Name] {
        &self.displays
    }

    pub(crate) fn led_names(&self) -> &[Name] {
        &self.leds
    }

    /// The shaft angle of horn `name`, in degrees, at `at`.
    pub(crate) fn horn_degrees(&self, name: &Name, at: Time) -> Option<f64> {
        let k = self.horns.iter().position(|horn| horn == name)?;
        self.committed
            .iter()
            .filter_map(|core| {
                if !matches!(core.shows(), Shows::Angle) {
                    return None;
                }
                let mdeg = core.angle_at(at).unwrap_or_else(|| {
                    let View::Degrees(mdeg) = core.view() else {
                        panic!("a shaft shows its angle in millidegrees");
                    };
                    mdeg
                });
                Some(mdeg as f64 / 1_000.0)
            })
            .nth(k)
    }

    /// Has every LED chain keep each latch, for a run that writes `leds.csv`. A session that
    /// writes nothing keeps only each chain's last latch.
    pub(crate) fn keep_shown(&mut self) {
        for core in self.committed.iter_mut() {
            core.keep_shown();
        }
        for ahead in &mut self.ahead {
            ahead.core.keep_shown();
        }
    }

    /// The name of each SD card and what it holds, in part order.
    pub(crate) fn cards(&self, circuit: &Circuit) -> Vec<(Name, crate::device::sd_card::Disk)> {
        (circuit.actives.iter().zip(&self.committed))
            .filter_map(|(chip, core)| {
                let disk = crate::device::sd_card::disk(core)?;
                Some((name(circuit, chip), disk.clone()))
            })
            .collect()
    }

    /// Looks at where each chip's CPUs stand from `now` on.
    pub(crate) fn look(&mut self, circuit: &Circuit, now: Time) {
        for (slot, ahead) in self.ahead.iter_mut().enumerate() {
            ahead.look(env(circuit, slot), &self.committed[slot], now);
        }
    }

    /// Ends the looks, and gives each chip's part, its looks up to `now` and the images it runs.
    pub(crate) fn end_looks<'a>(
        &mut self,
        circuit: &'a Circuit,
        now: Time,
    ) -> Vec<(Name, Places, Vec<&'a [u8]>)> {
        let mut found = Vec::new();
        for (ahead, chip) in self.ahead.iter_mut().zip(&circuit.actives) {
            if let (Some(looks), Some(part)) = (ahead.looks.take(), chip.part) {
                let images = circuit.netlist.part(part).model.images();
                found.push((name(circuit, chip), looks.end(now), images));
            }
        }
        found
    }

    /// Keeps each I2C bus on its edges through `window`, which lies past the accepted step. A copy
    /// that ran ahead runs again from its last commit.
    pub(crate) fn keep_i2c_on_edges(&mut self, window: &Range<Time>) {
        for (committed, ahead) in self.committed.iter_mut().zip(&mut self.ahead) {
            if crate::mcu::i2c_records::keep_on_edges(committed, window) {
                ahead.start_again(committed);
            }
        }
    }

    /// Each display part's committed core, in `displays` order.
    pub(crate) fn screens(&self) -> impl Iterator<Item = &dyn Hosted> {
        self.shown(|shows| matches!(shows, Shows::Screen { .. }))
    }

    /// Each chain's committed core, in `led_names` order.
    pub(crate) fn chains(&self) -> impl Iterator<Item = &dyn Hosted> {
        self.shown(|shows| matches!(shows, Shows::Leds { .. }))
    }

    /// Each committed device whose declared output passes `is`, in part order.
    fn shown(&self, is: impl Fn(Shows) -> bool) -> impl Iterator<Item = &dyn Hosted> {
        self.committed.iter().filter_map(move |core| match core {
            Core::Device(dev) if is(dev.shows()) => Some(&**dev),
            Core::Device(_) | Core::Mcu(_) | Core::Net(_) => None,
            #[cfg(test)]
            Core::Script(_) => None,
        })
    }

    /// The protocol and wiring warnings of the committed cores, each at its first time, and the
    /// unmodeled registers each copy touched and the restart it made by `through`, the accepted
    /// time.
    pub(crate) fn warnings(&self, circuit: &Circuit, through: Time) -> Vec<Diagnostic> {
        let mut found = Vec::new();
        for ((core, ahead), chip) in self.committed.iter().zip(&self.ahead).zip(&circuit.actives) {
            match &ahead.core {
                Core::Mcu(copy) => {
                    let symbol = |pc| mcu::symbolize(model(circuit, chip), pc);
                    for (at, note) in copy.notes(through) {
                        found.push(mcu::note(Ref::Part(name(circuit, chip)), at, note, symbol));
                    }
                }
                Core::Device(_) | Core::Net(_) => {}
                #[cfg(test)]
                Core::Script(_) => {}
            }
            match core {
                Core::Device(dev) => {
                    let part = || Ref::Part(name(circuit, chip));
                    for (rule, at) in dev.broke() {
                        found.push(Diagnostic::ChipProtocol {
                            part: part(),
                            at,
                            rule,
                        });
                    }
                    for (feature, at) in dev.unmodeled() {
                        found.push(Diagnostic::ChipUnmodeledFeature {
                            part: part(),
                            at,
                            feature,
                        });
                    }
                    if let Some((work, at)) = dev.supply_low() {
                        found.push(Diagnostic::ChipSupplyLow {
                            part: part(),
                            at,
                            work,
                        });
                    }
                    if let Some((at, sender)) = dev.miswired() {
                        found.push(Diagnostic::ChipLinkMiswired {
                            part: part(),
                            at,
                            sender: self.senders[usize::from(sender)].clone(),
                        });
                    }
                }
                Core::Mcu(_) | Core::Net(_) => {}
                #[cfg(test)]
                Core::Script(_) => {}
            }
        }
        found.extend(self.link_levels.values().cloned());
        found
    }

    /// Keeps each warning whose input has none of its code at its level yet.
    fn warn_levels(&mut self, levels: route::LevelWarnings) {
        for (input, diagnostic) in levels {
            self.link_levels
                .entry((input, diagnostic.code()))
                .or_insert(diagnostic);
        }
    }

    /// The first fault a committed core or a record landing reached, which ends the run there, by
    /// time and then part order.
    pub(crate) fn fault(&self, circuit: &Circuit) -> Option<Diagnostic> {
        let core = self
            .committed
            .iter()
            .zip(&circuit.actives)
            .filter_map(|(core, chip)| {
                let core = match core {
                    Core::Mcu(core) => core,
                    Core::Device(_) | Core::Net(_) => return None,
                    #[cfg(test)]
                    Core::Script(_) => return None,
                };
                let (at, fault) = core.fault()?;
                let symbol = |pc| mcu::symbolize(model(circuit, chip), pc);
                Some((
                    at,
                    mcu::fault(Ref::Part(name(circuit, chip)), at, fault, symbol),
                ))
            })
            .min_by_key(|&(at, _)| at);
        match (core, self.routing_fault.clone()) {
            (Some((a, fa)), Some((b, fb))) => Some(if a <= b { fa } else { fb }),
            (Some((_, f)), None) | (None, Some((_, f))) => Some(f),
            (None, None) => None,
        }
    }

    /// Each core's record cursor: every record it sent that ended by then is staged.
    #[cfg(test)]
    pub(crate) fn record_cursors(&self) -> Vec<Time> {
        self.ahead
            .iter()
            .map(|ahead| ahead.delivered.records)
            .collect()
    }

    /// Where each core was last committed.
    pub(crate) fn kept(&self) -> impl Iterator<Item = Time> {
        self.ahead.iter().map(|ahead| ahead.kept)
    }

    /// How far, in ps, rewinds threw away each core's runs.
    #[cfg(test)]
    pub(crate) fn discarded(&self) -> Vec<u64> {
        self.ahead.iter().map(|ahead| ahead.discarded).collect()
    }

    /// The copies each core runs ahead on. The next kept copy is cloned from these.
    #[cfg(test)]
    pub(crate) fn ahead_cores(&self) -> impl Iterator<Item = &Core> {
        self.ahead.iter().map(|ahead| &ahead.core)
    }

    /// The `SCL` and `SDA` nets of each I2C record a chip's copy holds that ends at `at`.
    pub(crate) fn i2c_records_at(&self, at: Time) -> impl Iterator<Item = [NetId; 2]> {
        (self.ahead.iter().flat_map(|ahead| ahead.core.records())).filter_map(move |record| {
            match record.kind {
                RecordKind::I2c { scl, sda, .. } if record.end == at => Some([scl, sda]),
                _ => None,
            }
        })
    }

    /// When `SCL` and `SDA` of chip `k`'s I2C bus of records would be low on their edges from `from`
    /// to `to`. The copy tells it, which has run to the end of the step under way.
    pub(crate) fn i2c_low_spans(
        &self,
        k: usize,
        from: Time,
        to: Time,
    ) -> [crate::mcu::LowSpans; 2] {
        match &self.ahead[k].core {
            Core::Mcu(mcu) => mcu.i2c_low_spans(from, to),
            _ => Default::default(),
        }
    }

    /// The first end after `at` of a chip's supply ramp, as its committed core holds them. A
    /// step lands there, since the conductance bends there, and a try across the bend would be
    /// rejected for its error.
    pub(crate) fn ramp_end_after(&self, circuit: &Circuit, at: Time) -> Option<Time> {
        self.ramps(circuit)
            .flat_map(|(ramp, changes)| changes.iter().map(move |c| c.at.as_ps() + ramp))
            .filter(|&end| end > at.as_ps())
            .min()
            .map(Time::from_ps)
    }

    /// Each committed core whose supply ramps, with its ramp in ps and its load changes.
    fn ramps<'a>(
        &'a self,
        circuit: &'a Circuit,
    ) -> impl Iterator<Item = (u64, &'a [crate::mcu::LoadChange])> {
        self.committed
            .iter()
            .zip(&circuit.actives)
            .filter_map(|(core, chip)| {
                let ramp = chip.supply.as_ref()?.ramp;
                (ramp > 0).then(|| (ramp, core.load_changes()))
            })
    }

    /// The first stop of any core up to `limit`, or `limit`. A step from the accepted time to
    /// here solves with every image constant. Runs a core only past where it has reached.
    /// `limit` is never past the next change of a world quantity or a device live input, so no
    /// run crosses one.
    pub(crate) fn horizon(&mut self, circuit: &Circuit, limit: Time) -> Time {
        let mut horizon = limit;
        for (k, ahead) in self.ahead.iter_mut().enumerate() {
            horizon = horizon.min(ahead.run_to(env(circuit, k), limit));
        }
        horizon
    }

    /// A step landed at `at`, no later than the last `horizon`, with `after` read on `x` and
    /// `before` in force until then. Each core that stops at `at` takes its sample from `x`,
    /// each core whose watches flipped takes them, and each core with a record pin on a record
    /// that ends at `at` takes it. So does each core whose device reads a world quantity or a
    /// live input that changes at `at`, so a run from its commit never crosses a change. Each
    /// such core, and each sender, is committed at `at`. Every other core keeps its copy run
    /// ahead. A copy that ran past `at`, as a retry shorter than its first try leaves it, runs
    /// again from its last commit to `at` first. Returns whether an image changed, and how many
    /// cores stopped at `at`.
    ///
    /// Two passes keep the landing free of part order. The first only reads: each sender stopped
    /// at `at` holds its records there, and they go to their receivers. The second is the only
    /// rewind and the only commit, so a receiver ahead of its sender in part order still takes
    /// the record, and the sender is still committed on its stop. A receiver answers each byte
    /// an SPI record reads as it takes it. After the second pass each sender of such a record
    /// takes the answer, on its kept core and on the copy that twins it, so the answer lands at
    /// the record's end whatever the part order.
    pub(crate) fn land(
        &mut self,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        before: &Levels,
        after: &Levels,
        checks: Option<&mut Checks>,
    ) -> (bool, u64) {
        let world = circuit.netlist.world();
        let landed = route::Landed {
            x,
            levels: after,
            cs_moved: &self.cs_moved,
        };
        let (mut incoming, mut answers, routing_fault, levels) =
            self.incoming(circuit, at, landed, checks);
        (self.routing).note_cs(&mut self.cs_moved, at, x, before, after);
        if let Some(fault) = routing_fault {
            self.routing_fault.get_or_insert((at, fault));
        }
        self.warn_levels(levels);
        let handed = (self.hands_on(at, x, before, after, &incoming))
            .map(|flips| self.hand_on(circuit, at, flips, &mut incoming, &mut answers))
            .unwrap_or_default();
        self.keep_landed(x, after);
        let on_air = self.air.is_some() && self.air(world, at);
        let mut changed = false;
        let mut stops = 0u64;
        for (k, (committed, ahead)) in self.committed.iter_mut().zip(&mut self.ahead).enumerate() {
            let env = env(circuit, k);
            debug_assert_eq!(
                committed.inputs().len(),
                env.inputs.schedules().len(),
                "a device's netlist part provides one schedule per declared live input"
            );
            let heard = on_air && self.air.as_ref().is_some_and(|air| air.is_station(k));
            let watched = circuit.active_watches(k);
            let levels = after.of(watched.clone());
            let flipped = before.of(watched) != levels;
            let stop = match ahead.reach {
                Reach::Stopped(stop) if stop.at == at => Some(stop),
                _ => None,
            };
            let records = incoming.get_mut(k).map(std::mem::take).unwrap_or_default();
            let event = Self::due_event(circuit, k, at);
            let tracks = committed.tracks_supply();
            if stop.is_none()
                && !flipped
                && records.is_empty()
                && !handed.contains(&k)
                && event.is_none()
                && !heard
                && !tracks
                && !world.changes_at(committed.reads(), at)
                && !env.inputs.changes_at(at)
            {
                continue;
            }
            if stop.is_some() {
                stops += 1;
            }
            // A sender stopped at `at` has reached `at`, so this leaves its copy and the
            // records the first pass read in place.
            ahead.rewind(env, committed, at);
            let image = ahead.core.drive().to_vec();
            let pulled_down = ahead.core.pulled_down().to_vec();
            let strong_pull_up = ahead.core.strong_pull_up().to_vec();
            let weaker = ahead.core.weaker().to_vec();
            let draw = ahead.core.draw();
            let load = ahead.core.load();
            changed |= image != committed.drive()
                || pulled_down != committed.pulled_down()
                || strong_pull_up != committed.strong_pull_up()
                || weaker != committed.weaker()
                || circuit.actives[k]
                    .supply
                    .as_ref()
                    .is_some_and(|s| s.steps(committed.load(), load))
                || draw != committed.draw();
            if stop.is_some_and(|stop| stop.sample) || tracks {
                let volts: Vec<f64> = circuit.actives[k]
                    .samples
                    .iter()
                    .map(|signal| signal.at(x))
                    .collect();
                ahead.core.sample(env, at, &volts);
            }
            if flipped {
                ahead.core.input(env, at, levels);
            }
            if !records.is_empty() {
                ahead.core.take(env, at, &records, &mut answers);
            }
            if let Some(event) = event {
                ahead.core.event(env, at, event.event());
            }
            assert_eq!(
                (
                    ahead.core.drive(),
                    ahead.core.pulled_down(),
                    ahead.core.strong_pull_up(),
                    ahead.core.weaker(),
                    ahead.core.draw(),
                    ahead.core.load()
                ),
                (
                    &image[..],
                    &pulled_down[..],
                    &strong_pull_up[..],
                    &weaker[..],
                    draw,
                    load
                ),
                "a sample, an input, a record or an event at a landing never changes an image"
            );
            let level = committed.held_level();
            ahead.commit(committed, &mut self.staged);
            changed |= committed.held_level() != level;
        }
        for answer in answers.into_vec() {
            // An I2C record's row carries what the targets answered, which it was staged
            // without.
            let staged = (self.staged.records.iter_mut().rev())
                .find(|row| row.sender == answer.sender && row.record.seq == answer.seq);
            if let Some(LinkRow {
                record:
                    Record {
                        kind: RecordKind::I2c { answer: slot, .. },
                        ..
                    },
                ..
            }) = staged
            {
                *slot = answer.miso.first().copied();
            }
            let (committed, ahead) = (
                &mut self.committed[answer.slot],
                &mut self.ahead[answer.slot],
            );
            assert!(
                matches!(ahead.reach, Reach::Twin(twin) if twin == at),
                "a sender is kept at its record's end"
            );
            committed.answered(at, &answer.miso);
            ahead.core.answered(at, &answer.miso);
            assert_eq!(
                (
                    committed.drive(),
                    committed.pulled_down(),
                    committed.strong_pull_up(),
                    committed.weaker(),
                ),
                (
                    ahead.core.drive(),
                    ahead.core.pulled_down(),
                    ahead.core.strong_pull_up(),
                    ahead.core.weaker(),
                ),
                "an answer never changes an image"
            );
        }
        for (k, (committed, ahead)) in self.committed.iter_mut().zip(&mut self.ahead).enumerate() {
            let draws = |supply: &Supply| supply.lows != [None, None];
            if circuit.actives[k].supply.as_ref().is_some_and(draws)
                && matches!(ahead.reach, Reach::Twin(twin) if twin == at)
            {
                changed |= ahead.settle_lows(env(circuit, k), committed, at);
            }
        }
        (changed, stops)
    }

    /// Keeps the solution and the watch levels the next records are read at.
    fn keep_landed(&mut self, x: &Solution, levels: &Levels) {
        if !self.routing.has_levels() {
            return;
        }
        match &mut self.landed {
            Some((landed_x, landed_levels)) => {
                landed_x.clone_from(x);
                landed_levels.clone_from(levels);
            }
            None => self.landed = Some((x.clone(), levels.clone())),
        }
    }

    /// Whether a landing at `at` hands on what the parts of the chain passed, and whether a
    /// supply changes there. It does where a part idles or has edges due with no idle to come,
    /// where one that passes edges on takes a record, and where a supply moves or its watch
    /// flips, since a part reads what came before that as it came.
    fn hands_on(
        &mut self,
        at: Time,
        x: &Solution,
        before: &Levels,
        after: &Levels,
        incoming: &[Vec<LinkRow>],
    ) -> Option<bool> {
        if self.rails_move(x) | self.supply_flips(before, after) {
            return Some(true);
        }
        let hands = self.chain.iter().any(|part| {
            let ahead = &self.ahead[part.slot];
            matches!(ahead.reach, Reach::Stopped(stop) if stop.at == at && stop.record)
                || (incoming
                    .get(part.slot)
                    .is_some_and(|records| !records.is_empty())
                    && ahead.core.relay().is_some())
        });
        hands.then_some(false)
    }

    /// Each net between two parts of the chain whose edges go on as records.
    pub(crate) fn linked_nets(&self) -> impl Iterator<Item = NetId> {
        (self.chain.iter())
            .filter_map(|part| self.committed[part.slot].relay())
            .filter(|relay| relay.carries())
            .flat_map(|relay| self.line_nets(relay.net()))
    }

    /// The nets of `net`'s line, which a record on one of them runs through.
    pub(crate) fn line_nets(&self, net: NetId) -> impl Iterator<Item = NetId> {
        self.routing.nets_with(net).iter().copied()
    }

    /// Whether a supply of the chain moved since it last did. Then it counts from `x`.
    fn rails_move(&mut self, x: &Solution) -> bool {
        let moved =
            (self.rails.iter()).any(|&(net, volts)| (x.voltage(net) - volts).abs() > RAIL_MOVE_V);
        if moved {
            for (net, volts) in &mut self.rails {
                *volts = x.voltage(*net);
            }
        }
        moved
    }

    /// Whether the supply watch of a part of the chain flips.
    fn supply_flips(&self, before: &Levels, after: &Levels) -> bool {
        (self.chain.iter().filter_map(|part| part.supply))
            .any(|k| before.of(k..k + 1) != after.of(k..k + 1))
    }

    /// Hands every edge the parts of the chain passed by `at` to the next part, as records, each
    /// part after the one that feeds it. So a frame goes down a chain of any length at one
    /// landing, and each part reads each edge at its own time. A part first takes the records of
    /// `incoming` that are its own. Where a supply `flips`, and after that while a part has read
    /// a record in part, the chain also reads what was sent so far of each `Pulses` record a
    /// chip is still sending. The levels are those of the landing before `at`, at which the
    /// parts read those edges. Each part that took one stands at `at` on its copy ahead, for the
    /// caller to commit. Returns their slots.
    fn hand_on(
        &mut self,
        circuit: &Circuit,
        at: Time,
        flips: bool,
        incoming: &mut [Vec<LinkRow>],
        answers: &mut Answers,
    ) -> Vec<usize> {
        let mut handed = Vec::new();
        if flips || self.partial {
            let flying = self.flying(circuit, at);
            self.partial = !flying.is_empty();
            for (from, by, record) in flying {
                let taking = Taking::Part(by);
                self.give(circuit, at, from, &record, None, taking, &mut handed);
            }
        }
        for i in 0..self.chain.len() {
            let slot = self.chain[i].slot;
            if let Some(records) = incoming.get_mut(slot).map(std::mem::take)
                && !records.is_empty()
            {
                let core = self.stand(circuit, slot, at);
                core.take(env(circuit, slot), at, &records, answers);
                handed.push(slot);
            }
            if let Core::Device(core) = &mut self.ahead[slot].core {
                core.idle_linked(env(circuit, slot), at);
            }
            if !(self.ahead[slot].core.relay()).is_some_and(|relay| relay.holds(at)) {
                if flips && self.judge_standing(circuit, at, slot) {
                    handed.push(slot);
                }
                continue;
            }
            let core = self.stand(circuit, slot, at);
            let stood = core.relay().and_then(pulse::Relay::left_high);
            let record = core.send_on(at).expect("a relay sends the edges it holds");
            handed.push(slot);
            self.give(
                circuit,
                at,
                slot,
                &record,
                stood,
                Taking::Whole,
                &mut handed,
            );
            let sender = self.ahead[slot].delivered.sender;
            self.staged.records.push(LinkRow { sender, record });
        }
        handed.sort_unstable();
        handed.dedup();
        handed
    }

    /// Hands on before a supply flips at `at`, where every stop has landed and no landing
    /// follows that would commit the parts.
    fn hand_on_before_flip(&mut self, circuit: &Circuit, at: Time) {
        for slot in self.hand_on(circuit, at, true, &mut [], &mut Answers::default()) {
            self.ahead[slot].commit(&mut self.committed[slot], &mut self.staged);
        }
    }

    /// The copy ahead of `slot`, at `at`.
    fn stand(&mut self, circuit: &Circuit, slot: usize, at: Time) -> &mut Core {
        let ahead = &mut self.ahead[slot];
        // A copy stopped at `at` is there, and keeps its stop for the landing.
        if !matches!(ahead.reach, Reach::Stopped(stop) if stop.at == at) {
            ahead.rewind(env(circuit, slot), &self.committed[slot], at);
        }
        &mut ahead.core
    }

    /// Each `Pulses` record a chip is still sending at `at`, with its sender's slot and the time
    /// its levels are read by. A chip that stops at `at` has not landed there, so its levels are
    /// read up to just before.
    fn flying(&self, circuit: &Circuit, at: Time) -> Vec<(usize, Time, Record)> {
        let mut flying = Vec::new();
        let cores = self.committed.iter().zip(&self.ahead).enumerate();
        for (slot, (core, ahead)) in cores {
            if !circuit.actives[slot].sends || core.relay().is_some() {
                continue;
            }
            let by = match ahead.reach {
                Reach::Stopped(stop) if stop.at == at => Time::from_ps(at.as_ps() - 1),
                _ => at,
            };
            let records = core.in_flight(&ahead.core, by).into_iter();
            flying.extend(
                records
                    .filter(|record| matches!(record.kind, RecordKind::Pulses { .. }))
                    .map(|record| (slot, by, record)),
            );
        }
        flying
    }

    /// Judges the high the output of `slot` has stood at, with no edge since, at the levels that
    /// end at `at`. Returns whether there is one.
    fn judge_standing(&mut self, circuit: &Circuit, at: Time, slot: usize) -> bool {
        if (self.ahead[slot].core.relay()).is_none_or(|relay| relay.left_high().is_none()) {
            return false;
        }
        let Core::Device(core) = self.stand(circuit, slot, at) else {
            return false;
        };
        let Some((record, since)) = core.relay_mut().and_then(|relay| relay.stands_high(at)) else {
            return false;
        };
        let checked = self.judge(circuit, at, slot, &record, Some(since));
        self.warn_levels(checked.levels);
        true
    }

    /// Checks the levels `record`, a `Pulses` record of the chip in slot `from`, puts on its line.
    ///
    /// What a part of the chain passes on is judged as edges are. The pin's rating judges a high
    /// past it, and a high outside an input's guarantee warns when the first that lasts
    /// [`BAND_HOLD_PS`] ends. `stood` is when that line went high, when the record finds it high.
    fn judge(
        &mut self,
        circuit: &Circuit,
        at: Time,
        from: usize,
        record: &Record,
        stood: Option<Time>,
    ) -> route::Checked {
        let landed = (self.landed.as_ref()).map(|(x, levels)| route::Landed {
            x,
            levels,
            cs_moved: &self.cs_moved,
        });
        let sender = circuit.actives[from].part;
        let passed = circuit.actives[from].takes.pulses.is_some();
        let highs = match passed {
            true => PassedHighs::spans(record, stood),
            false => Vec::new(),
        };
        let width = |&(from, to): &(Time, Time)| to.as_ps() - from.as_ps();
        let held = highs.iter().find(|high| width(high) >= BAND_HOLD_PS);
        let seen_at = held.map_or(at, |&(_, ends)| ends);
        let mut checked = (self.routing).check(&circuit.netlist, sender, record, seen_at, landed);
        if let Some(Diagnostic::ChipLinkUnsupported { at: ends, .. }) = &mut checked.fault {
            *ends = at;
        }
        if passed {
            checked.levels.retain(|((_, level, ..), warning)| {
                let brief = *level == LinkLevel::High
                    && held.is_none()
                    && matches!(warning, Diagnostic::ChipInputLevel(_));
                !brief && !warning.is_past_a_link_rating()
            });
        }
        if checked.fault.is_none()
            && let (Some(&(first, _)), Some(&(_, last))) = (highs.first(), highs.last())
        {
            let width_ps = highs.iter().map(width).sum();
            let highs = checked.highs.drain(..);
            let highs = highs.map(|(pin, volts, supply)| PassedHighs {
                pin,
                volts,
                supply,
                first,
                last,
                width_ps,
            });
            self.staged.highs.extend(highs);
        }
        checked
    }

    /// Gives `record`, a `Pulses` record of the chip in slot `from`, to each part of the chain
    /// that takes it at `at`. A part that does not read it still has its line at the level the
    /// record leaves. `stood` is when that line went high, when the record finds it high.
    #[allow(clippy::too_many_arguments)]
    fn give(
        &mut self,
        circuit: &Circuit,
        at: Time,
        from: usize,
        record: &Record,
        stood: Option<Time>,
        taking: Taking,
        handed: &mut Vec<usize>,
    ) {
        let netlist = &circuit.netlist;
        let mut checked = self.judge(circuit, at, from, record, stood);
        if let Some(fault) = checked.fault.take() {
            self.routing_fault.get_or_insert((at, fault));
            return;
        }
        for i in 0..self.chain.len() {
            let slot = self.chain[i].slot;
            let chip = &circuit.actives[slot];
            let Some(seen) = (self.routing).seen_by(netlist, chip.part, chip.takes, record) else {
                continue;
            };
            let takes = checked.takes(chip.part);
            let sender = self.ahead[from].delivered.sender;
            let core = match taking {
                Taking::Last => &mut self.committed[slot],
                Taking::Part(_) | Taking::Whole => self.stand(circuit, slot, at),
            };
            let env = env(circuit, slot);
            match taking {
                Taking::Part(by) if takes => core.cut(env, at, by, &seen),
                Taking::Whole | Taking::Last if takes => {
                    let record = seen.into_owned();
                    core.take(
                        env,
                        at,
                        &[LinkRow { sender, record }],
                        &mut Answers::default(),
                    );
                }
                _ => {
                    if let (Core::Device(core), RecordKind::Pulses { pulses, .. }) =
                        (core, &record.kind)
                    {
                        core.stands_at(pulses.idle);
                    }
                }
            }
            handed.push(slot);
        }
        self.warn_levels(checked.levels);
    }

    /// `horizon` for the step from `at`, the accepted step, when it may end a call to `to`,
    /// `None` when `at` already ends one. Each core kept at `at`, as each that took something
    /// there is, runs to `limit` first. Each other core runs only up to the first stop found
    /// so far, so it is at the step's end when that is where the step lands, and a commit there
    /// costs a copy and no run. Before it runs, it is committed at `at` when its copy is there
    /// and either the step may reach `to` or it was last committed more than `max_step` ps
    /// before the first stop found so far, or than `reach` when that is later. Once the first
    /// stop is known, each core still last committed more than `max_step` ps before it, or
    /// before `reach`, is committed at `at` too, as [`Ahead::keep`] does, and then runs to that
    /// stop. A chip's copy runs in pieces with snapshots between, so a later commit behind it
    /// starts near it. An input after the step lands no later than
    /// its end, or than `reach`, so it runs no core again over more than `max_step` ps. No core
    /// committed here took anything at `at`, so its commit there is the one a landing would
    /// have made. Returns the first stop, which `horizon` from `at` to `limit` would.
    pub(crate) fn near_horizon(
        &mut self,
        circuit: &Circuit,
        at: Time,
        limit: Time,
        reach: Time,
        max_step: u64,
        to: Option<Time>,
    ) -> Time {
        #[cfg(test)]
        if self.keep_every {
            if to.is_none_or(|to| at.as_ps() + max_step > to.as_ps()) {
                let cores = self.committed.iter_mut().zip(&mut self.ahead).enumerate();
                for (k, (committed, ahead)) in cores {
                    if ahead.kept < at {
                        ahead.keep(env(circuit, k), committed, at, &mut self.staged);
                    }
                }
            }
            return self.horizon(circuit, limit);
        }
        let stale = |kept: Time, by: Time| {
            kept < at && kept.as_ps().saturating_add(max_step) < by.max(reach).as_ps()
        };
        let every = max_step / SNAPSHOTS_PER_STEP;
        let mut horizon = limit;
        for (k, ahead) in self.ahead.iter_mut().enumerate() {
            if ahead.kept == at {
                horizon = horizon.min(ahead.run_snapshotted(env(circuit, k), limit, every));
            }
        }
        let cores = self.committed.iter_mut().zip(&mut self.ahead).enumerate();
        for (k, (committed, ahead)) in cores {
            if ahead.kept == at {
                continue;
            }
            let there = matches!(ahead.reach, Reach::Done(reached) if reached == at);
            let last = to.is_none_or(|to| horizon >= to);
            if there && (last || stale(ahead.kept, horizon)) {
                ahead.keep(env(circuit, k), committed, at, &mut self.staged);
            }
            horizon = horizon.min(ahead.run_snapshotted(env(circuit, k), horizon, every));
        }
        let cores = self.committed.iter_mut().zip(&mut self.ahead).enumerate();
        for (k, (committed, ahead)) in cores {
            if stale(ahead.kept, horizon) {
                ahead.keep(env(circuit, k), committed, at, &mut self.staged);
                ahead.run_to(env(circuit, k), horizon);
            }
        }
        horizon
    }

    /// Whether a frame ends on the air at `at`, where the copies have run to.
    pub(crate) fn frame_ends(&self, at: Time) -> bool {
        self.air.as_ref().is_some_and(|air| {
            (air.stations().iter()).any(|&slot| self.ahead[slot].frame_stopped_at(at).is_some())
        })
    }

    /// The air's part of a landing at `at`, before the second pass. Each frame a station's copy
    /// stopped on there goes to every other station tuned to its channel, in station order,
    /// frames in station order too. Each station's copy is put at `at` first, and each sender's
    /// copy takes the OR of the answers before it runs on. Returns whether a frame landed, so
    /// the second pass keeps every station at `at`. Never inlined, so a landing with no air
    /// runs the code it ran before the air.
    #[inline(never)]
    fn air(&mut self, world: &World, at: Time) -> bool {
        let Some(air) = &self.air else {
            return false;
        };
        let frames: Vec<(usize, AirFrame)> = (air.stations().iter())
            .filter_map(|&slot| {
                let frame = self.ahead[slot].frame_stopped_at(at)?;
                Some((slot, frame.clone()))
            })
            .collect();
        if frames.is_empty() {
            return false;
        }
        let mut acks = vec![Ack::None; frames.len()];
        // A frame to or from the network carries its signal. Two other stations hear each
        // other at the air's fixed signal.
        let net = (self.committed.iter()).position(|core| matches!(core, Core::Net(_)));
        let link = match net.map(|slot| &self.committed[slot]) {
            Some(Core::Net(net)) => net.signal(),
            _ => air::SIGNAL,
        };
        for &slot in air.stations() {
            let ahead = &mut self.ahead[slot];
            // A copy stopped at `at` is there, and keeps its stop for the second pass.
            if !matches!(ahead.reach, Reach::Stopped(stop) if stop.at == at) {
                ahead.rewind(Env::world_only(world), &self.committed[slot], at);
            }
            let Some(channel) = ahead.core.tuned() else {
                continue;
            };
            let image = ahead.core.drive().to_vec();
            for ((sender, frame), ack) in frames.iter().zip(&mut acks) {
                let signal = if net == Some(slot) || net == Some(*sender) {
                    link
                } else {
                    air::SIGNAL
                };
                if *sender != slot
                    && frame.channel == channel
                    && ahead.core.hear(at, frame, signal, *sender) == Ack::Acked
                {
                    *ack = Ack::Acked;
                }
            }
            assert_eq!(ahead.core.drive(), image, "a frame never changes an image");
        }
        #[cfg(test)]
        if let Some(lose) = air.lose_ack {
            for ((_, frame), ack) in frames.iter().zip(&mut acks) {
                if lose(frame) {
                    *ack = Ack::None;
                }
            }
        }
        for ((sender, _), ack) in frames.iter().zip(acks) {
            let core = &mut self.ahead[*sender].core;
            core.drop_aired();
            core.acked(at, ack);
        }
        #[cfg(test)]
        if let Some(air) = &mut self.air {
            air.log.extend(frames);
        }
        true
    }

    /// Loses the ACK of each frame `lose` picks, from the next landing on.
    #[cfg(test)]
    pub(crate) fn lose_acks(&mut self, lose: fn(&AirFrame) -> bool) {
        if let Some(air) = &mut self.air {
            air.lose_ack = Some(lose);
        }
    }

    /// Queues `msdu` from the network's router to `sta` at `at` after bringing the network's
    /// committed and ahead copies into twin agreement at `accepted`. Callers must resettle any
    /// unaccepted landing after this so the solver sees the new network stop.
    #[cfg(test)]
    pub(crate) fn queue_network_msdu(
        &mut self,
        world: &World,
        accepted: Time,
        at: Time,
        sta: orbe_net::Mac,
        msdu: &[u8],
    ) -> Result<(), crate::session::NetworkSendRejected> {
        let Some(slot) = self
            .committed
            .iter()
            .position(|core| matches!(core, Core::Net(_)))
        else {
            return Err(crate::session::NetworkSendRejected::NoNetwork);
        };
        if !matches!(self.ahead[slot].reach, Reach::Twin(twin) if twin == accepted) {
            self.ahead[slot].rewind(Env::world_only(world), &self.committed[slot], accepted);
            self.ahead[slot].commit(&mut self.committed[slot], &mut self.staged);
        }
        match &mut self.committed[slot] {
            Core::Net(net) => net
                .send_msdu(at, sta, msdu)
                .map_err(|_| crate::session::NetworkSendRejected::EventInPast)?,
            _ => unreachable!(),
        }
        match &mut self.ahead[slot].core {
            Core::Net(net) => net
                .send_msdu(at, sta, msdu)
                .expect("twin matches committed network"),
            _ => unreachable!(),
        }
        Ok(())
    }

    /// Runs `f` on both committed and ahead copies of the network after syncing them at
    /// `accepted` and running them on to `now`, where no frame ends in between. Then each row `f`
    /// makes at or before the last delivery is staged, which the next one would drop. The rows
    /// the network made again on the way to `now` are not, since that delivery had them. The
    /// committed copy keeps its rows: a rewind makes them again, and that delivery drops the
    /// copies. Callers must resettle any unaccepted landing afterwards.
    pub(crate) fn with_network_twin<R>(
        &mut self,
        world: &World,
        accepted: Time,
        now: Time,
        mut f: impl FnMut(&mut orbe_net::Network) -> R,
    ) -> Option<R> {
        self.with_net_twin(world, accepted, |net| {
            let stop = net.run_until(now);
            debug_assert!(stop.is_none(), "a frame that ends by now has landed");
        })?;
        self.drain_network_rows_already_due();
        let result = self.with_net_twin(world, accepted, |net| net.with_network(&mut f));
        let due = self.drain_network_rows_already_due();
        self.staged.net.extend(due);
        result
    }

    /// Runs `f` on both committed and ahead copies of the network's core after syncing them
    /// at `accepted`, as [`Self::with_network_twin`] does.
    pub(crate) fn with_net_twin<R>(
        &mut self,
        world: &World,
        accepted: Time,
        mut f: impl FnMut(&mut crate::air::Net) -> R,
    ) -> Option<R> {
        let slot = self
            .committed
            .iter()
            .position(|core| matches!(core, Core::Net(_)))?;
        if !matches!(self.ahead[slot].reach, Reach::Twin(twin) if twin == accepted) {
            self.ahead[slot].rewind(Env::world_only(world), &self.committed[slot], accepted);
            self.ahead[slot].commit(&mut self.committed[slot], &mut self.staged);
        }
        let result = match &mut self.committed[slot] {
            Core::Net(net) => f(net),
            _ => unreachable!(),
        };
        match &mut self.ahead[slot].core {
            Core::Net(net) => {
                let _ = f(net);
            }
            _ => unreachable!(),
        }
        Some(result)
    }

    /// Takes each network row the copy run ahead holds from at or before the last delivery.
    fn drain_network_rows_already_due(&mut self) -> Vec<HeldRow> {
        let mut due = Vec::new();
        for ahead in &mut self.ahead {
            if let (Core::Net(net), Some(through)) = (&mut ahead.core, ahead.delivered.through) {
                net.drain_rows(through, |row| due.push(row));
            }
        }
        due
    }

    /// Each frame a landing handed on, with its sender's slot.
    #[cfg(test)]
    pub(crate) fn aired(&self) -> &[(usize, AirFrame)] {
        self.air.as_ref().map_or(&[], |air| &air.log)
    }

    /// The first time in `[from, until]` (stepped by `step`) at which active core `slot` is tuned
    /// to a channel, measured on a clone of its committed copy so `max_step_ps` lookahead never
    /// shifts the time.
    #[cfg(test)]
    pub(crate) fn first_tuned_in(
        &self,
        slot: usize,
        from: Time,
        until: Time,
        step: u64,
    ) -> Option<Time> {
        let mut core = self.committed[slot].clone();
        let world = World::default();
        let mut at = from;
        while at <= until {
            let _ = core.run_until(Env::world_only(&world), at);
            if core.tuned().is_some() {
                return Some(at);
            }
            at = Time::from_ps(at.as_ps() + step);
        }
        None
    }

    /// The run ends at `at`, where every stop up to `at` has landed. Every record still in
    /// flight there, of any kind, is held to its lines and its levels on the last landing's
    /// solution, as a record that ends at a landing is. A part on a line that would miss it is
    /// the fault this returns, which ends the run on it, and no target takes that round.
    /// Otherwise each pulse target takes the part sent by then of each `Pulses` record on its
    /// line, unless it would not read the record's levels, and each part of the chain hands
    /// what it passed by then on to the next. No target takes part of an `Spi` record, which it
    /// takes only whole.
    pub(crate) fn cut(&mut self, circuit: &Circuit, at: Time) -> Option<Diagnostic> {
        let flying: Vec<(Option<PartId>, Record)> = self
            .committed
            .iter()
            .zip(&self.ahead)
            .zip(&circuit.actives)
            .flat_map(|((core, ahead), chip)| {
                let records = core.in_flight(&ahead.core, at).into_iter();
                records.map(move |record| (chip.part, record))
            })
            .collect();
        let mut checked: Vec<route::Checked> = flying
            .iter()
            .map(|(sender, record)| {
                self.routing.check(
                    &circuit.netlist,
                    *sender,
                    record,
                    at,
                    self.landed.as_ref().map(|(x, levels)| route::Landed {
                        x,
                        levels,
                        cs_moved: &self.cs_moved,
                    }),
                )
            })
            .collect();
        let fault = flying
            .iter()
            .zip(&mut checked)
            .filter_map(|((sender, record), checked)| {
                let name = sender.map(|part| &circuit.netlist.part(part).name);
                Some(((name, record.seq), checked.fault.take()?))
            })
            .min_by(|(a, _), (b, _)| a.cmp(b));
        if let Some((_, fault)) = fault {
            return Some(fault);
        }
        for (k, (core, chip)) in self.committed.iter_mut().zip(&circuit.actives).enumerate() {
            if chip.takes.pulses.is_none() {
                continue;
            }
            for ((_, record), checked) in flying.iter().zip(&checked) {
                if matches!(record.kind, RecordKind::Pulses { .. })
                    && checked.takes(chip.part)
                    && let Some(seen) =
                        (self.routing).seen_by(&circuit.netlist, chip.part, chip.takes, record)
                {
                    core.cut(env(circuit, k), at, at, &seen);
                }
            }
        }
        for checked in checked {
            self.warn_levels(checked.levels);
        }
        for i in 0..self.chain.len() {
            let slot = self.chain[i].slot;
            let core = &mut self.committed[slot];
            let stood = core.relay().and_then(pulse::Relay::left_high);
            if let Some(record) = core.send_on(at) {
                let taking = Taking::Last;
                self.give(circuit, at, slot, &record, stood, taking, &mut Vec::new());
            }
        }
        self.routing_fault.take().map(|(_, fault)| fault)
    }

    /// The event whose time is this landing, on the device in this slot.
    fn due_event(circuit: &Circuit, slot: usize, at: Time) -> Option<&Declared> {
        let part = circuit.actives[slot].part?;
        let (_, events, _) = circuit.netlist.part(part).model.device()?;
        events.at(at)
    }

    /// The records that end at `at`, read from each sender stopped there and listed for each
    /// chip that takes them, ordered by end, then by sender name, then by sequence, and an open
    /// answer for each SPI record that reads, plus the first routing fault if any record cannot
    /// reach its net faithfully, and each level a taker would not read or its rating would not
    /// take. A taker that would read a level wrong does not take that record. Reads only: no
    /// rewind, no commit, no cursor and no reach moves. With `checks`, those of the records that
    /// ended on the same solution, a record like one of them is not checked again.
    fn incoming(
        &self,
        circuit: &Circuit,
        at: Time,
        landed: route::Landed<'_>,
        mut checks: Option<&mut Checks>,
    ) -> (
        Vec<Vec<LinkRow>>,
        Answers,
        Option<Diagnostic>,
        route::LevelWarnings,
    ) {
        let mut answers = Answers::default();
        let mut levels = Vec::new();
        if self.senders.is_empty() {
            return (Vec::new(), answers, None, levels);
        }
        let mut routing_fault: Option<((&Name, u64), Diagnostic)> = None;
        let mut incoming = vec![Vec::new(); self.ahead.len()];
        for (slot, ahead) in self.ahead.iter().enumerate() {
            let Reach::Stopped(stop) = ahead.reach else {
                continue;
            };
            if stop.at != at || !stop.record {
                debug_assert!(
                    stop.at != at || ahead.core.records().is_empty(),
                    "a core stopped without the record flag holds no records"
                );
                continue;
            }
            // `record` is set on a frame's stop too. Only a sender has a slot in `senders`, and
            // only a sender holds records.
            if !circuit.actives[slot].sends {
                debug_assert!(
                    ahead.core.records().is_empty(),
                    "a core that sends no records holds none"
                );
                continue;
            }
            let after = ahead.delivered.records;
            let sender_part = circuit.actives[slot].part;
            let sender_name = &self.senders[usize::from(ahead.delivered.sender)];
            for record in ahead.core.records() {
                debug_assert!(
                    record.end > after && record.end == at,
                    "a held record ends at its sender's stop"
                );
                // A `CS` that moved inside the transfer is that record's own.
                let known = (checks.as_deref_mut())
                    .filter(|_| landed.framed(record))
                    .map(|checks| {
                        let like = |(from, seen, _): &(usize, Record, _)| {
                            *from == slot && route::checks_alike(seen, record)
                        };
                        let k = checks.iter().position(like).unwrap_or_else(|| {
                            let (netlist, landed) = (&circuit.netlist, Some(landed));
                            let found =
                                (self.routing).check(netlist, sender_part, record, at, landed);
                            checks.push((slot, record.clone(), found));
                            checks.len() - 1
                        });
                        &mut checks[k].2
                    });
                let mut fresh = None;
                let checked = known.unwrap_or_else(|| {
                    let (netlist, landed) = (&circuit.netlist, Some(landed));
                    fresh.insert((self.routing).check(netlist, sender_part, record, at, landed))
                });
                if let Some(fault) = checked.fault.take() {
                    let key = (sender_name, record.seq);
                    if routing_fault.as_ref().is_none_or(|(best, _)| key < *best) {
                        routing_fault = Some((key, fault));
                    }
                    continue;
                }
                if let RecordKind::Spi { spi, .. } = &record.kind
                    && spi.reads() > 0
                {
                    answers.open(slot, ahead.delivered.sender, record.seq, spi.reads());
                    if checked.miso_held {
                        answers.hold_low();
                    }
                }
                if let RecordKind::I2c { i2c, .. } = &record.kind
                    && i2c.reads()
                {
                    answers.open(slot, ahead.delivered.sender, record.seq, 1);
                }
                for (list, chip) in incoming.iter_mut().zip(&circuit.actives) {
                    if !checked.takes(chip.part) {
                        continue;
                    }
                    if let Some(seen) =
                        self.routing
                            .seen_by(&circuit.netlist, chip.part, chip.takes, record)
                    {
                        list.push(LinkRow {
                            sender: ahead.delivered.sender,
                            record: seen.into_owned(),
                        });
                    }
                }
                levels.append(&mut checked.levels);
            }
        }
        if let Some((_, fault)) = routing_fault {
            return (Vec::new(), Answers::default(), Some(fault), Vec::new());
        }
        for list in &mut incoming {
            list.sort_by(|a, b| self.record_key(a).cmp(&self.record_key(b)));
        }
        (incoming, answers, None, levels)
    }

    fn record_key<'a>(&'a self, row: &LinkRow) -> (Time, &'a Name, u64) {
        let sender = &self.senders[usize::from(row.sender)];
        (row.record.end, sender, row.record.seq)
    }

    /// Applies each supply-gate transition in `switches` at `at`, committing each affected copy
    /// there so both copies hold the post-switch state and image immediately.
    pub(crate) fn apply_gate_switches(
        &mut self,
        circuit: &Circuit,
        at: Time,
        switches: &[(usize, GateSwitch)],
    ) {
        if (switches.iter()).any(|(k, _)| self.chain.iter().any(|part| part.slot == *k)) {
            self.hand_on_before_flip(circuit, at);
        }
        for &(k, switch) in switches {
            let (committed, ahead) = (&mut self.committed[k], &mut self.ahead[k]);
            if !matches!(ahead.reach, Reach::Twin(twin) if twin == at) {
                ahead.rewind(env(circuit, k), committed, at);
                ahead.commit(committed, &mut self.staged);
            }
            committed.apply_gate_switch(switch);
            ahead.core.apply_gate_switch(switch);
        }
    }

    /// After a restart at `at`, with `after` read on `x`, the held solve, and `before` read on the
    /// step. Every stop at `at` is landed by then, so each core whose watches flipped, or whose
    /// supply gate released during settle, takes `after`'s levels.
    pub(crate) fn input(
        &mut self,
        circuit: &Circuit,
        at: Time,
        x: &Solution,
        before: &Levels,
        after: &Levels,
        switched: &[(usize, GateSwitch)],
    ) {
        (self.routing).note_cs(&mut self.cs_moved, at, x, before, after);
        if self.rails_move(x) | self.supply_flips(before, after) {
            self.hand_on_before_flip(circuit, at);
            self.keep_landed(x, after);
        }
        for (k, (committed, ahead)) in self.committed.iter_mut().zip(&mut self.ahead).enumerate() {
            let watched = circuit.active_watches(k);
            let levels = after.of(watched.clone());
            if before.of(watched) == levels
                && !switched
                    .iter()
                    .any(|&(slot, switch)| slot == k && matches!(switch, GateSwitch::Released))
            {
                continue;
            }
            ahead.input(env(circuit, k), committed, at, levels, &mut self.staged);
        }
    }

    /// Each core's image in force.
    pub(crate) fn images(&self) -> Vec<Image> {
        self.committed.iter().map(Image::of).collect()
    }

    /// Whether the cores' stops at `at`, one at least, take nothing from the solution there: no
    /// sample, no frame on the air, and of records only an SPI bus's.
    pub(crate) fn stops_plainly(&self, at: Time) -> bool {
        let mut stopped = false;
        let plain = self.ahead.iter().all(|ahead| match ahead.reach {
            Reach::Stopped(stop) if stop.at == at => {
                stopped = true;
                let records = || ahead.core.records();
                let spi = |record: &Record| matches!(record.kind, RecordKind::Spi { .. });
                !stop.sample
                    && (!stop.record || !records().is_empty() && records().iter().all(spi))
                    && ahead.core.keeps_held(at)
            }
            _ => true,
        });
        stopped && plain && !self.partial
    }

    /// Whether `images` are the cores' in force.
    pub(crate) fn show(&self, images: &[Image]) -> bool {
        (self.committed.iter().zip(images)).all(|(core, image)| image.is(core))
    }

    /// The slot of each chip whose supply draws for lines it holds as records.
    pub(crate) fn holders(&self) -> Vec<usize> {
        let holds = |slot: &usize| matches!(&self.committed[*slot], Core::Mcu(mcu) if mcu.holds());
        (0..self.committed.len()).filter(holds).collect()
    }

    /// What the chip in `slot` held of each line from its last stop, at `from`, to the one it is
    /// at now, `at`, and whether its pins change there. `None` when it does not stop there.
    pub(crate) fn held_since(&self, slot: usize, from: Time, at: Time) -> Option<([f64; 2], bool)> {
        let ahead = &self.ahead[slot];
        match (&ahead.core, ahead.reach) {
            (Core::Mcu(mcu), Reach::Stopped(stop)) if stop.at == at => Some((
                mcu.held_shares(from, at),
                mcu.drive() != self.committed[slot].drive(),
            )),
            _ => None,
        }
    }

    /// Has the supply of the chip in `slot` draw `shares` from `at`, where it was committed, until
    /// [`Self::settle`]. Returns whether that changes its image.
    pub(crate) fn hold(&mut self, slot: usize, at: Time, shares: [f64; 2]) -> bool {
        let before = self.committed[slot].held_level();
        assert!(
            matches!(self.ahead[slot].reach, Reach::Twin(twin) if twin == at),
            "a draw is held from a commit"
        );
        for core in [&mut self.committed[slot], &mut self.ahead[slot].core] {
            if let Core::Mcu(mcu) = core {
                mcu.hold(shares);
            }
        }
        before != shares
    }

    /// Ends a [`Self::hold`] at `at`: the supply of the chip in `slot` draws what it holds up to
    /// its next stop. Returns whether that changes its image.
    pub(crate) fn settle(&mut self, circuit: &Circuit, slot: usize, at: Time) -> bool {
        let (committed, ahead) = (&mut self.committed[slot], &mut self.ahead[slot]);
        let before = committed.held_level();
        ahead.rewind(env(circuit, slot), committed, at);
        if let Core::Mcu(mcu) = &mut ahead.core {
            mcu.let_go(at);
        }
        ahead.commit(committed, &mut self.staged);
        committed.held_level() != before
    }

    /// Delivers each copy through `through`, which every copy has done everything up to. Returns
    /// every byte delivered since the last call, in the order stop bits ended, then by part
    /// name, then in its chip's USART order, then in the order its chip sent them. The TWI
    /// phases wait for `phases`, and the records for `records`.
    pub(crate) fn deliver(&mut self, through: Time) -> impl Iterator<Item = SerialByte> {
        for ahead in &mut self.ahead {
            assert!(ahead.has_done(through), "a copy delivers only what it did");
            ahead
                .delivered
                .deliver(&mut ahead.core, through, &mut self.staged);
        }
        let usarts = &self.usarts;
        let key = |staged: &Staged| {
            let usart = staged.byte.usart;
            let part = &usarts[usize::from(usart)].0;
            (staged.end, part, usart, staged.seq)
        };
        let bytes = &mut self.staged.bytes;
        bytes.sort_unstable_by(|a, b| key(a).cmp(&key(b)));
        bytes.drain(..).map(|staged| staged.byte)
    }

    /// Every TWI phase delivered since the last call, in the order phases ended, then in `twis`
    /// order.
    pub(crate) fn phases(&mut self) -> impl Iterator<Item = I2cRow> {
        let phases = &mut self.staged.phases;
        phases.sort_unstable_by_key(|staged| (staged.end, staged.row.twi));
        phases.drain(..).map(|staged| staged.row)
    }

    /// The records staged since the last [`Actives::records`], in the order they were staged.
    pub(crate) fn staged_records(&self) -> &[LinkRow] {
        &self.staged.records
    }

    /// Every record staged since the last call, ordered by end, then by sender name, then by
    /// sequence.
    pub(crate) fn records(&mut self) -> Vec<LinkRow> {
        let mut records = std::mem::take(&mut self.staged.records);
        records.sort_by(|a, b| self.record_key(a).cmp(&self.record_key(b)));
        records
    }

    /// The highs the parts of the chain passed on since the last call, in the order they landed.
    pub(crate) fn passed_highs(&mut self) -> Vec<PassedHighs> {
        std::mem::take(&mut self.staged.highs)
    }

    /// Every network row staged since the last call, in the order the network made them.
    pub(crate) fn net_rows(&mut self) -> Vec<HeldRow> {
        std::mem::take(&mut self.staged.net)
    }

    /// The signal the committed network's links carry, when there is a network.
    pub(crate) fn net_signal(&self) -> Option<orbe_model::air::Signal> {
        self.committed.iter().find_map(|core| match core {
            Core::Net(net) => Some(net.signal()),
            _ => None,
        })
    }

    /// The part of the station in `slot`, a chip's part or a test script's. `None` for a
    /// station with no part, such as a radio script.
    pub(crate) fn station_part(&self, circuit: &Circuit, slot: usize) -> Option<Name> {
        match (circuit.actives[slot].part, &self.committed[slot]) {
            (Some(part), _) => Some(circuit.netlist.part(part).name.clone()),
            #[cfg(test)]
            (None, Core::Script(script)) => {
                script.part_name().and_then(|name| Name::new(name).ok())
            }
            _ => None,
        }
    }

    /// The slot of each chip with a radio on the air, in slot order.
    pub(crate) fn radios(&self) -> Vec<usize> {
        (self.air.iter())
            .flat_map(|air| air.stations())
            .copied()
            .filter(|&slot| matches!(self.committed[slot], Core::Mcu(_)))
            .collect()
    }

    /// Whether the chip in `slot` can use a network its radio joined, on the committed run.
    pub(crate) fn linked(&self, slot: usize) -> bool {
        matches!(&self.committed[slot], Core::Mcu(mcu) if mcu.linked())
    }

    /// The slot of the station whose radio opened the MQTT client `client_id` on station
    /// address `sta`, on the committed network.
    pub(crate) fn mqtt_opener(&self, sta: [u8; 6], client_id: &str) -> Option<usize> {
        self.committed.iter().find_map(|core| match core {
            Core::Net(net) => net.opener(sta, client_id),
            _ => None,
        })
    }

    /// The committed network, after the last accepted step.
    pub(crate) fn network(&self) -> Option<&orbe_net::Network> {
        self.committed.iter().find_map(|core| match core {
            Core::Net(net) => Some(net.network()),
            _ => None,
        })
    }

    /// Every display row staged since the last call, ordered by time, then by part name, then
    /// in the order its part made them.
    pub(crate) fn rows(&mut self) -> Vec<Rectangle> {
        let mut rows = std::mem::take(&mut self.staged.rows);
        let displays = &self.displays;
        rows.sort_by(|a, b| {
            let key = |row: &Rectangle| (row.at, &displays[usize::from(row.part)]);
            key(a).cmp(&key(b))
        });
        rows
    }
}

/// The world and live-input schedules visible to active chip `slot`.
fn env(circuit: &Circuit, slot: usize) -> Env<'_> {
    let world = circuit.netlist.world();
    let inputs = circuit.actives[slot]
        .part
        .and_then(|part| circuit.netlist.part(part).model.device())
        .map_or(&crate::device::NO_INPUTS, |(_, _, inputs)| inputs);
    Env::new(world, inputs)
}

/// The netlist chip of a microcontroller's part.
fn model<'c>(circuit: &'c Circuit, chip: &Chip) -> &'c crate::netlist::Chip {
    let part = chip.part.expect("a microcontroller is a part");
    match &circuit.netlist.part(part).model {
        crate::netlist::Model::Chip(model) => model,
        _ => unreachable!("a microcontroller's core belongs to a chip part"),
    }
}

/// The name of a chip's part. A test's script chip is no part and carries its own.
pub(crate) fn name(circuit: &Circuit, chip: &Chip) -> Name {
    match chip.part {
        Some(part) => circuit.netlist.part(part).name.clone(),
        None => match &chip.core {
            #[cfg(test)]
            Core::Script(core) => core.name(),
            Core::Device(_) | Core::Mcu(_) | Core::Net(_) => {
                unreachable!("only a test's script chip and the network are no part")
            }
        },
    }
}
