//! The kind table. One row per kind generates its `Model` or `Chip` variant, its wire variant,
//! its resolve call and its entry in [`engine_kinds`]. An analog kind's answers are its [`Kind`]
//! impl, in its own file. `docs/engine/add-a-kind.md` says how to add one.

use serde::Deserialize;

use orbe_model::Time;

use super::json::ParseCtx;
use super::{Chip, LevelField, NetId, Rating, RatingKind, Schedule, Serial, SerialField, Value};
use crate::element::{Device, Observed, OwnedCapacitor, OwnedInductor, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::newton::Side;
use crate::world::Quantity as WorldQuantity;

/// What an analog kind answers. One impl per kind, in the kind's own file.
///
/// Every method without a default is required, so a kind that leaves one out does not compile.
/// The defaults are the schedule answers, which only a source, a switch and a potentiometer have,
/// and the world-driven field, which only a resistor has.
pub(crate) trait Kind {
    /// Its nets, in the order of its `PINS`.
    fn pins(&self) -> &[NetId];
    /// The internal nodes, branches and junction slots it adds to the system.
    fn unknowns(&self) -> Unknowns;
    /// The capacitors it owns, in index order. Each takes one of its first branches.
    fn charges(&self) -> Vec<OwnedCapacitor>;
    /// The inductors it owns, in index order. Each takes a branch after its capacitors.
    fn inductors(&self) -> Vec<OwnedInductor>;
    /// Adds its conductances and currents at the conditions and iterate `stamp` holds. It runs
    /// on every Newton iteration, so mark it `#[inline]`.
    fn stamp(&self, stamp: &mut Stamp<'_>);
    /// Whether its stamp reads the Newton iterate. A junction reads it through
    /// `Stamp::junction`. A linear regulator reads its last branch current and input voltage
    /// through `Stamp::prior`. Every other stamp reads only the call's conditions, so on a
    /// circuit where no part reads the iterate every iteration of one call stamps the same
    /// system.
    fn reads_iterate(&self) -> bool;
    /// Start voltages for its junction slots.
    fn initial(&self, out: &mut [f64]);
    /// After a solve, limits its junctions from `prior` into `next` and checks their currents.
    fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update;
    /// Limits its junctions from `prior` into `next` at a predicted solution, without checking
    /// currents. Must write the same `next` as [`update`](Self::update).
    fn linearise(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) {
        if !next.is_empty() {
            let _ = self.update(probe, prior, next);
        }
    }
    /// [`update`](Self::update) with the solve's time and side, for a kind whose nonlinear law
    /// reads a time-varying parameter.
    fn update_at(
        &self,
        probe: &Probe<'_>,
        _at: Time,
        _side: Side,
        prior: &[f64],
        next: &mut [f64],
    ) -> Update {
        self.update(probe, prior, next)
    }
    /// Whether every iterate quantity [`stamp`](Self::stamp) reads moved within Newton's
    /// tolerance from `before` to `after`, so a second solve would reproduce this iterate. Only
    /// called on parts where [`reads_iterate`](Self::reads_iterate) is true, after
    /// [`update_at`](Self::update_at) passed.
    fn stamp_settled(
        &self,
        _before: &Probe<'_>,
        _after: &Probe<'_>,
        _prior: &[f64],
        _next: &[f64],
    ) -> bool {
        debug_assert!(
            !self.reads_iterate(),
            "a kind that reads the iterate must implement stamp_settled"
        );
        true
    }
    /// The pin pairs it joins at DC. A chain of them is a DC path for `net.floating`.
    fn dc_paths(&self) -> &'static [(usize, usize)];
    /// The quantities a run observes on it, in `Quantity` order. [`TWO_PIN`] for a two-pin
    /// part.
    ///
    /// [`TWO_PIN`]: crate::element::TWO_PIN
    fn quantities(&self) -> &'static [Quantity];
    /// Its current rating with the quantity that rating bounds, and its power rating, which
    /// bounds `p`.
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>);
    /// Its `quantities` at `at`, in that order. `None` when it has none.
    fn observe(&self, probe: &Probe<'_>, at: Time, side: Side) -> Option<Observed>;
    /// How it carries a steady current between its pins.
    fn conduction(&self) -> Conduction;

    /// Its next source jump, contact edge or position move strictly after `at`.
    fn next_change_after(&self, _at: Time) -> Option<Time> {
        None
    }
    /// The settable level schedule named `field`, with its unit.
    fn level(&self, _field: &str) -> Option<LevelField<'_>> {
        None
    }
    /// [`level`](Self::level)'s schedule, for appending one event.
    fn level_mut(&mut self, _field: &str) -> Option<&mut Schedule<Value>> {
        None
    }
    /// Whether this part has any settable level schedule.
    fn has_level(&self) -> bool {
        false
    }
    /// The serial waveform, with the document field that holds it.
    fn serial(&self) -> Option<SerialField<'_>> {
        None
    }
    /// [`serial`](Self::serial)'s waveform, for appending one send.
    fn serial_mut(&mut self) -> Option<&mut Serial> {
        None
    }
    /// Updates every world-driven field on this part that reads `quantity`.
    fn follow_world(&mut self, _quantity: WorldQuantity, _schedule: &Schedule<Value>) {}
}

/// How a part carries a steady current between its pins. `orbe check` reads it to find an LED
/// with nothing in series to limit its current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conduction {
    /// It holds each net it is on at a set voltage, as ground does. A voltage source or a
    /// linear regulator.
    Fixes,
    /// It carries the current on without limiting it. A junction or a switch.
    Passes,
    /// It joins its first pin to its second while it is on. A transistor's collector and
    /// emitter, or drain and source, by pin index.
    Switches(usize, usize),
    /// Its resistance limits the current. A resistor or a potentiometer.
    Limits,
    /// None of these. A current source, a capacitor, an inductor, an op-amp or a chip.
    Other,
    /// Each pair joins the way a switch joins its two pins. A relay's `com` to `no` and
    /// `com` to `nc`. The coil is not one of them.
    Contacts(&'static [(usize, usize)]),
}

/// How many of a row's pins are required: `required <n>` on a chip row names the first `n`,
/// and a row without it requires them all.
macro_rules! required {
    ($pins:expr) => {
        $pins.len()
    };
    ($pins:expr, $required:expr) => {
        $required
    };
}

macro_rules! define_kinds {
    (
        analog {
            $(
                $(#[$meta:meta])*
                $variant:ident($ty:ty), $name:literal, $wire:ty, $resolve:path, $pins:expr;
            )*
        }
        chip {
            $(
                $(#[$chip_meta:meta])*
                $chip:ident $(required $required:expr)?, $chip_name:literal, $chip_wire:ty,
                $chip_resolve:path, $chip_pins:expr;
            )*
        }
    ) => {
        /// The closed set of part kinds.
        /// Pin order is that kind's `PINS` const.
        #[derive(Clone, Debug, PartialEq)]
        pub enum Model {
            $(
                $(#[$meta])*
                $variant($ty),
            )*
            /// A package modelled as a behavioural black box. A new chip kind is a `Chip` variant,
            /// not a `Model` variant.
            Chip(Chip),
        }

        const KINDS: &[(&str, &[&str], usize)] = &[
            $(($name, $pins, required!($pins)),)*
            $(
                $(#[$chip_meta])*
                ($chip_name, $chip_pins, required!($chip_pins $(, $required)?)),
            )*
        ];

        /// The wire format of one part. The variant order is the order serde lists the kinds in
        /// when it meets an unknown one.
        #[derive(Deserialize)]
        #[serde(tag = "kind", deny_unknown_fields)]
        pub(crate) enum WirePart {
            $(
                #[serde(rename = $name)]
                $variant(Box<$wire>),
            )*
            $(
                $(#[$chip_meta])*
                #[serde(rename = $chip_name)]
                $chip(Box<$chip_wire>),
            )*
        }

        impl WirePart {
            pub(crate) fn name(&self) -> &String {
                match self {
                    $(WirePart::$variant(wire) => &wire.name,)*
                    $(
                        $(#[$chip_meta])*
                        WirePart::$chip(wire) => &wire.name,
                    )*
                }
            }

            pub(crate) fn resolve(self, ctx: ParseCtx<'_>) -> Option<Model> {
                match self {
                    $(WirePart::$variant(wire) => {
                        let resolve: fn(ParseCtx<'_>, $wire) -> Option<$ty> = $resolve;
                        resolve(ctx, *wire).map(Model::$variant)
                    })*
                    $(
                        $(#[$chip_meta])*
                        WirePart::$chip(wire) => {
                            $chip_resolve(ctx, *wire).map(|part| Model::Chip(Chip::$chip(Box::new(part))))
                        }
                    )*
                }
            }
        }

        impl Model {
            /// Pin names in the order of `pins()`. An `esp32`, an `esp32s3` or an `atmega328p` lists only the pins
            /// it has nets on.
            pub fn pin_names(&self) -> &[&'static str] {
                match self {
                    $(Model::$variant(_) => $pins,)*
                    Model::Chip(chip) => chip_pin_names(chip),
                }
            }

            /// The quantities a run observes on this part, in `Quantity` order. A two-pin part has
            /// `i`, `v` and `p`, and so does a relay, of its coil. A BJT has `ib`, `ic` and `p`. An
            /// `nmos` or a `pmos` has `id` and `p`. A linear regulator has `iin`, `iout` and `p`. A chip, an op-amp
            /// and a potentiometer have none.
            pub fn quantities(&self) -> &'static [Quantity] {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::quantities(part),)*
                    Model::Chip(_) => &[],
                }
            }

            pub fn pins(&self) -> &[NetId] {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::pins(part),)*
                    Model::Chip(chip) => chip_pins(chip),
                }
            }

            /// Rated quantities in `RatingKind` order, each with the quantity it bounds. A
            /// current rating bounds `iout` on a linear regulator, `ic` on a BJT, `id` on an
            /// `nmos` or a `pmos`, and `i` on every other part. A `null` rating is left out.
            pub fn ratings(&self) -> Vec<(RatingKind, Quantity, &Rating)> {
                let (current, power) = match self {
                    $(Model::$variant(part) => <$ty as Kind>::ratings(part),)*
                    Model::Chip(_) => (None, None),
                };
                let current = current.map(|(quantity, v)| (RatingKind::Current, quantity, v));
                let power = power.map(|v| (RatingKind::Power, Quantity::P, v));
                current.into_iter().chain(power).collect()
            }

            /// How this part carries a steady current between its pins.
            pub fn conduction(&self) -> Conduction {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::conduction(part),)*
                    Model::Chip(_) => Conduction::Other,
                }
            }

            /// The next contact edge, source jump, potentiometer move, device event, or device
            /// live-input change strictly after `at`.
            pub fn next_change_after(&self, at: Time) -> Option<Time> {
                if let Some((_, events, inputs)) = self.device() {
                    return match (events.next_after(at), inputs.next_after(at)) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                }
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::next_change_after(part, at),)*
                    Model::Chip(_) => None,
                }
            }

            /// The settable level schedule named `field`, with its unit: a `steps` voltage
            /// (`voltage`), a `steps` current (`current`), a potentiometer (`position`), or a
            /// device's live input. A `step`, `pulse`, or `serial` source has none.
            pub fn level(&self, field: &str) -> Option<LevelField<'_>> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::level(part, field),)*
                    Model::Chip(_) => {
                        let (row, _, inputs) = self.device()?;
                        let index = row.inputs.iter().position(|spec| spec.name == field)?;
                        let spec = &row.inputs[index];
                        Some(LevelField {
                            schedule: inputs.schedule(index),
                            field: spec.name,
                            unit: spec.unit,
                        })
                    }
                }
            }

            /// [`level`](Self::level)'s schedule, for appending one event.
            pub fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::level_mut(part, field),)*
                    Model::Chip(_) => {
                        let (row, inputs) = self.live_inputs_mut()?;
                        let index = row.inputs.iter().position(|spec| spec.name == field)?;
                        Some(inputs.schedule_mut(index))
                    }
                }
            }

            /// Whether this part has at least one settable level field.
            pub(crate) fn has_level(&self) -> bool {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::has_level(part),)*
                    Model::Chip(_) => self.device().is_some_and(|(row, _, _)| !row.inputs.is_empty()),
                }
            }

            /// The serial waveform, with the document field that holds it. A `serial` voltage or
            /// current.
            pub fn serial(&self) -> Option<SerialField<'_>> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::serial(part),)*
                    Model::Chip(_) => None,
                }
            }

            pub(super) fn serial_mut(&mut self) -> Option<&mut Serial> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::serial_mut(part),)*
                    Model::Chip(_) => None,
                }
            }

            pub(super) fn follow_world(
                &mut self,
                quantity: WorldQuantity,
                schedule: &Schedule<Value>,
            ) {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::follow_world(part, quantity, schedule),)*
                    Model::Chip(_) => {}
                }
            }

            /// [`Kind::reads_iterate`]. A chip reads it when its passive stamp does.
            #[inline]
            pub(crate) fn reads_iterate(&self) -> bool {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::reads_iterate(part),)*
                    Model::Chip(chip) => crate::chip::reads_iterate(chip),
                }
            }

            pub(crate) fn initial(&self, out: &mut [f64]) {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::initial(part, out),)*
                    Model::Chip(_) => {}
                }
            }

            pub(crate) fn update(
                &self,
                probe: &Probe<'_>,
                at: Time,
                side: Side,
                prior: &[f64],
                next: &mut [f64],
            ) -> Update {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::update_at(part, probe, at, side, prior, next),)*
                    Model::Chip(_) => Update::default(),
                }
            }

            #[inline]
            pub(crate) fn linearise(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::linearise(part, probe, prior, next),)*
                    Model::Chip(_) => {}
                }
            }

            #[inline]
            pub(crate) fn stamp_settled(
                &self,
                before: &Probe<'_>,
                after: &Probe<'_>,
                prior: &[f64],
                next: &[f64],
            ) -> bool {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::stamp_settled(part, before, after, prior, next),)*
                    Model::Chip(_) => true,
                }
            }

            pub(crate) fn dc_paths(&self) -> &'static [(usize, usize)] {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::dc_paths(part),)*
                    Model::Chip(chip) => crate::chip::dc_paths(chip),
                }
            }

            pub(crate) fn observe(
                &self,
                probe: &Probe<'_>,
                at: Time,
                side: Side,
            ) -> Option<Observed> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::observe(part, probe, at, side),)*
                    Model::Chip(_) => None,
                }
            }
        }

        impl Device for Model {
            #[inline]
            fn unknowns(&self) -> Unknowns {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::unknowns(part),)*
                    Model::Chip(chip) => crate::chip::unknowns(chip),
                }
            }

            #[inline]
            fn charges(&self) -> Vec<OwnedCapacitor> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::charges(part),)*
                    Model::Chip(_) => Vec::new(),
                }
            }

            #[inline]
            fn inductors(&self) -> Vec<OwnedInductor> {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::inductors(part),)*
                    Model::Chip(_) => Vec::new(),
                }
            }

            // Always, as `active::stamp` says.
            #[inline(always)]
            fn stamp(&self, stamp: &mut Stamp<'_>) {
                match self {
                    $(Model::$variant(part) => <$ty as Kind>::stamp(part, stamp),)*
                    Model::Chip(_) => {
                        if let Some(passive) = crate::chip::passive(self) {
                            crate::chip::stamp(passive, *stamp.chip(), stamp);
                        }
                    }
                }
            }
        }
    };
}

/// Every kind name, in wire order, with its pin names and how many of them are required.
///
/// The required pins are the first `n` of the names, and a part must give each a net. The rest
/// may go unwired. Every kind requires all its pins but `esp32` and `esp32s3`, which require `VCC` and
/// `GND` and takes any of its GPIOs, `atmega328p`, which requires the DIP's 28 and takes `ADC6`
/// and `ADC7` where the package has them, and `ws2812`, whose `DOUT` is optional.
pub fn engine_kinds() -> &'static [(&'static str, &'static [&'static str], usize)] {
    KINDS
}

/// Whether a part of `kind` answers for its own supply: it has a supply and a ground pin, or it
/// is a source. A module of parts that do not, such as a relay module, is judged by its own pins.
pub fn states_power(kind: &str) -> bool {
    KINDS
        .iter()
        .any(|(name, pins, _)| *name == kind && crate::ratings::kind_states_power(name, pins))
}

/// A limit on the voltage between two pins of a kind, by its key under `ratings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairLimit {
    /// Such as `collector_emitter_voltage`.
    pub key: &'static str,
    /// The pin the sheet names first, and the pin its voltage is over.
    pub pin: &'static str,
    pub over: &'static str,
}

/// The limit of each pair of a transistor's pins, for a transistor `kind`. Empty for any other.
pub fn pair_limits(kind: &str) -> Vec<PairLimit> {
    use crate::semiconductor::{Bjt, Mosfet};
    let (pins, pairs) = match kind {
        "npn" | "pnp" => (Bjt::PINS, Bjt::PAIRS),
        "nmos" | "pmos" => (Mosfet::PINS, Mosfet::PAIRS),
        _ => return Vec::new(),
    };
    pairs
        .into_iter()
        .map(|(pin, over, key)| PairLimit {
            key: key.strip_prefix("ratings.").unwrap_or(key),
            pin: pins[pin],
            over: pins[over],
        })
        .collect()
}

/// The fields of every part of `kind` that a session's input changes while it runs, the ones
/// [`Model::level`] holds: a potentiometer's or a changeover switch's `position`, a switch's
/// `closed`, a load cell's `weight`, and any live inputs a device kind declares. A source has a settable level only on a `steps` waveform, so it has none here.
/// Empty for a kind no input changes this way.
pub fn live_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "potentiometer" => &[crate::passive::Potentiometer::LEVEL],
        "load_cell" => &[crate::passive::LoadCell::LEVEL],
        "switch" => &[crate::passive::Switch::LEVEL],
        "changeover_switch" => &[crate::passive::ChangeoverSwitch::LEVEL],
        "hc_sr04" => <crate::device::hc_sr04::model::HcSr04 as orbe_model::Device>::INPUTS,
        "hc_sr501" => <crate::device::hc_sr501::model::HcSr501 as orbe_model::Device>::INPUTS,
        "sd_card" => <crate::device::sd_card::model::SdCard as orbe_model::Device>::INPUTS,
        "quadrature_encoder" => {
            <crate::device::quadrature_encoder::model::QuadratureEncoder as orbe_model::Device>::INPUTS
        }
        "detent_knob" => {
            <crate::device::detent_knob::model::DetentKnob as orbe_model::Device>::INPUTS
        }
        "ds3231" => <crate::device::ds3231::model::Ds3231 as orbe_model::Device>::INPUTS,
        "neo6m" => <crate::device::neo6m::model::Neo6m as orbe_model::Device>::INPUTS,
        "mpu6050" | "qmi8658" => &crate::device::mpu6050::model::axes::AXES,
        "axp2101" => <crate::device::axp2101::model::Axp2101 as orbe_model::Device>::INPUTS,
        #[cfg(feature = "test-live")]
        "test_live" => <crate::device::test_live::TestLiveDevice as orbe_model::Device>::INPUTS,
        _ => &[],
    }
}

fn chip_pin_names(chip: &Chip) -> &[&'static str] {
    use crate::chip::Ne555;
    use crate::device::{
        Axp2101, Bmp280, Co5300, Cst816, DetentKnob, Dht22, Ds18b20, Ds3231, Hc595, HcSr04,
        Hd44780, Hd44780I2c, Hx711, IrReceiver, IrRemote, Max7219, Mpu6050, Neo6m, PulsesReplay,
        Qmi8658, QuadratureEncoder, Sg90, SpiReplay, Ssd1306, St7789, St77916, Ws2812,
    };

    match chip {
        Chip::Ne555(_) => &Ne555::PINS,
        Chip::Atmega328p(mcu) => &mcu.names,
        Chip::SpiReplay(_) => &SpiReplay::PINS,
        Chip::St7789(_) | Chip::Ili9341(_) | Chip::Gc9a01(_) => &St7789::PINS,
        Chip::St77916(_) => &St77916::PINS,
        Chip::Co5300(_) => &Co5300::PINS,
        Chip::SdCard(_) => &crate::device::SdCard::PINS,
        Chip::Ssd1306(_) | Chip::Sh1106(_) => &Ssd1306::PINS,
        Chip::Hd44780I2c(_) => &Hd44780I2c::PINS,
        Chip::Hd44780(_) => &Hd44780::PINS,
        Chip::Cst816(_) | Chip::Cst9217(_) => &Cst816::PINS,
        Chip::Dht22(_) => &Dht22::PINS,
        Chip::Ds18b20(_) => &Ds18b20::PINS,
        Chip::HcSr501(_) => &crate::device::HcSr501::PINS,
        Chip::Bmp280(_) | Chip::Bme280(_) => &Bmp280::PINS,
        Chip::Mpu6050(_) => &Mpu6050::PINS,
        Chip::Qmi8658(_) => &Qmi8658::PINS,
        Chip::Axp2101(_) => &Axp2101::PINS,
        Chip::Ds3231(_) => &Ds3231::PINS,
        Chip::Hx711(_) => &Hx711::PINS,
        Chip::IrReceiver(_) => &IrReceiver::PINS,
        Chip::IrRemote(_) => &IrRemote::PINS,
        Chip::Neo6m(_) => &Neo6m::PINS,
        Chip::Hc595(_) => &Hc595::PINS,
        Chip::Ahct125(_) => &crate::device::Ahct125::PINS,
        Chip::HcSr04(_) => &HcSr04::PINS,
        Chip::Max7219(_) => &Max7219::PINS,
        Chip::Esp32(mcu) => &mcu.names,
        Chip::Esp32s3(mcu) => &mcu.names,
        Chip::Ws2812(part) => &Ws2812::PINS[..part.pins.len()],
        Chip::PulsesReplay(_) => &PulsesReplay::PINS,
        Chip::Sg90(_) => &Sg90::PINS,
        Chip::QuadratureEncoder(_) => &QuadratureEncoder::PINS,
        Chip::DetentKnob(_) => &DetentKnob::PINS,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => &crate::device::test_live::TestLive::PINS,
    }
}

fn chip_pins(chip: &Chip) -> &[NetId] {
    match chip {
        Chip::Ne555(part) => &part.pins,
        Chip::Atmega328p(part) => &part.pins,
        Chip::SpiReplay(part) => &part.pins,
        Chip::St7789(part) | Chip::Ili9341(part) | Chip::Gc9a01(part) => &part.pins,
        Chip::St77916(part) => &part.pins,
        Chip::Co5300(part) => &part.pins,
        Chip::SdCard(part) => &part.pins,
        Chip::Ssd1306(part) | Chip::Sh1106(part) => &part.pins,
        Chip::Hd44780I2c(part) => &part.pins,
        Chip::Hd44780(part) => &part.pins,
        Chip::Cst816(part) | Chip::Cst9217(part) => &part.pins,
        Chip::Dht22(part) => &part.pins,
        Chip::Ds18b20(part) => &part.pins,
        Chip::HcSr501(part) => &part.pins,
        Chip::Bmp280(part) | Chip::Bme280(part) => &part.pins,
        Chip::Mpu6050(part) => &part.pins,
        Chip::Qmi8658(part) => &part.pins,
        Chip::Axp2101(part) => &part.pins,
        Chip::Ds3231(part) => &part.pins,
        Chip::Hx711(part) => &part.pins,
        Chip::IrReceiver(part) => &part.pins,
        Chip::IrRemote(part) => &part.pins,
        Chip::Neo6m(part) => &part.pins,
        Chip::Hc595(part) => &part.pins,
        Chip::Ahct125(part) => &part.pins,
        Chip::HcSr04(part) => &part.pins,
        Chip::Max7219(part) => &part.pins,
        Chip::Ws2812(part) => &part.pins,
        Chip::PulsesReplay(part) => &part.pins,
        Chip::Esp32(part) => &part.pins,
        Chip::Esp32s3(part) => &part.pins,
        Chip::Sg90(part) => &part.pins,
        Chip::QuadratureEncoder(part) => &part.pins,
        Chip::DetentKnob(part) => &part.pins,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(part) => &part.pins,
    }
}

define_kinds! {
    analog {
        Resistor(crate::passive::Resistor), "resistor",
            crate::passive::resistor::WireResistor, crate::passive::resistor::resolve_resistor,
            &crate::passive::Resistor::PINS;
        Potentiometer(crate::passive::Potentiometer), "potentiometer",
            crate::passive::potentiometer::WirePotentiometer,
            crate::passive::potentiometer::resolve_potentiometer,
            &crate::passive::Potentiometer::PINS;
        VoltageSource(crate::passive::VoltageSource), "voltage_source",
            crate::passive::voltage_source::WireVoltageSource,
            crate::passive::voltage_source::resolve_voltage_source,
            &crate::passive::VoltageSource::PINS;
        CurrentSource(crate::passive::CurrentSource), "current_source",
            crate::passive::current_source::WireCurrentSource,
            crate::passive::current_source::resolve_current_source,
            &crate::passive::CurrentSource::PINS;
        Diode(crate::semiconductor::Junction), "diode",
            crate::semiconductor::junction::WireJunction,
            crate::semiconductor::junction::resolve_junction,
            &crate::semiconductor::Junction::PINS;
        #[doc = "The same device equation as `Diode`. Its own kind, so an LED-only quantity needs no flag."]
        Led(crate::semiconductor::Junction), "led",
            crate::semiconductor::junction::WireJunction,
            crate::semiconductor::junction::resolve_junction,
            &crate::semiconductor::Junction::PINS;
        #[doc = "A forward junction and a breakdown junction. See [`Zener`](crate::semiconductor::Zener)."]
        Zener(crate::semiconductor::Zener), "zener",
            crate::semiconductor::zener::WireZener, crate::semiconductor::zener::resolve_zener,
            &crate::semiconductor::Junction::PINS;
        #[doc = "A static linear regulator. See [`LinearRegulator`](crate::chip::LinearRegulator)."]
        LinearRegulator(crate::chip::LinearRegulator), "linear_regulator",
            crate::chip::regulator::WireLinearRegulator, crate::chip::regulator::resolve_regulator,
            &crate::chip::LinearRegulator::PINS;
        Npn(crate::semiconductor::Npn), "npn",
            crate::semiconductor::transistor::WireBjt, crate::semiconductor::transistor::resolve_npn,
            &crate::semiconductor::Bjt::PINS;
        #[doc = "The same device equations as `Npn`, with every junction voltage and pin current negated."]
        Pnp(crate::semiconductor::Pnp), "pnp",
            crate::semiconductor::transistor::WireBjt, crate::semiconductor::transistor::resolve_pnp,
            &crate::semiconductor::Bjt::PINS;
        #[doc = "An N-channel MOSFET. Level 1, bulk tied to the source."]
        Nmos(crate::semiconductor::Nmos), "nmos",
            crate::semiconductor::transistor::WireMosfet,
            crate::semiconductor::transistor::resolve_nmos,
            &crate::semiconductor::Mosfet::PINS;
        #[doc = "The same device equations as `Nmos`, with every terminal voltage and the drain current negated."]
        Pmos(crate::semiconductor::Pmos), "pmos",
            crate::semiconductor::transistor::WireMosfet,
            crate::semiconductor::transistor::resolve_pmos,
            &crate::semiconductor::Mosfet::PINS;
        Capacitor(crate::passive::Capacitor), "capacitor",
            crate::passive::capacitor::WireCapacitor, crate::passive::capacitor::resolve_capacitor,
            &crate::passive::Capacitor::PINS;
        Inductor(crate::passive::Inductor), "inductor",
            crate::passive::inductor::WireInductor, crate::passive::inductor::resolve_inductor,
            &crate::passive::Inductor::PINS;
        #[doc = "A coil and a contact that follows the coil current. Passive, with one state."]
        Relay(crate::chip::Relay), "relay",
            crate::chip::relay::WireRelay, crate::chip::relay::resolve_relay,
            &crate::chip::Relay::PINS;
        Switch(crate::passive::Switch), "switch",
            crate::passive::switch::WireSwitch, crate::passive::switch::resolve_switch,
            &crate::passive::Switch::PINS;
        #[doc = "A slider that joins `com` to one of two pins. See [`ChangeoverSwitch`](crate::passive::ChangeoverSwitch)."]
        ChangeoverSwitch(crate::passive::ChangeoverSwitch), "changeover_switch",
            crate::passive::changeover_switch::WireChangeoverSwitch,
            crate::passive::changeover_switch::resolve_changeover_switch,
            &crate::passive::ChangeoverSwitch::PINS;
        #[doc = "One op-amp channel with one pole. See [`OpAmp`](crate::chip::OpAmp)."]
        OpAmp(crate::chip::OpAmp), "op_amp",
            crate::chip::op_amp::WireOpAmp, crate::chip::op_amp::resolve_op_amp,
            &crate::chip::OpAmp::PINS;
        #[doc = "A three-pin analog temperature sensor. See [`AnalogTempSensor`](crate::chip::AnalogTempSensor)."]
        AnalogTempSensor(crate::chip::AnalogTempSensor), "analog_temp_sensor",
            crate::chip::analog_temp_sensor::WireAnalogTempSensor,
            crate::chip::analog_temp_sensor::resolve_analog_temp_sensor,
            &crate::chip::AnalogTempSensor::PINS;
        #[doc = "A brushed DC motor, its winding and shaft as one circuit. See [`DcMotor`](crate::chip::DcMotor)."]
        DcMotor(crate::chip::DcMotor), "dc_motor",
            crate::chip::dc_motor::WireDcMotor, crate::chip::dc_motor::resolve_dc_motor,
            &crate::chip::DcMotor::PINS;
        #[doc = "One bridge of a motor driver, two half bridges. See [`HBridge`](crate::chip::HBridge)."]
        HBridge(crate::chip::HBridge), "h_bridge",
            crate::chip::h_bridge::WireHBridge, crate::chip::h_bridge::resolve_h_bridge,
            &crate::chip::HBridge::PINS;
        #[doc = "A bridge of four strain gauges on a bar. See [`LoadCell`](crate::passive::LoadCell)."]
        LoadCell(crate::passive::LoadCell), "load_cell",
            crate::passive::load_cell::WireLoadCell,
            crate::passive::load_cell::resolve_load_cell,
            &crate::passive::LoadCell::PINS;
    }
    chip {
        Ne555, "ne555",
            crate::chip::ne555::WireNe555, crate::chip::ne555::resolve_ne555,
            &crate::chip::Ne555::PINS;
        Atmega328p required crate::mcu::Atmega328p::REQUIRED, "atmega328p",
            crate::mcu::atmega328p::WireAtmega328p, crate::mcu::atmega328p::resolve_atmega328p,
            &crate::mcu::Atmega328p::PINS;
        SpiReplay, "spi_replay",
            crate::device::spi_replay::WireSpiReplay, crate::device::spi_replay::resolve_spi_replay,
            &crate::device::SpiReplay::PINS;
        St7789, "st7789",
            crate::device::tft::WireSt7789, crate::device::tft::resolve_st7789,
            &crate::device::St7789::PINS;
        Ili9341, "ili9341",
            crate::device::tft::WireSt7789, crate::device::tft::resolve_ili9341,
            &crate::device::St7789::PINS;
        Gc9a01, "gc9a01",
            crate::device::tft::WireSt7789, crate::device::tft::resolve_gc9a01,
            &crate::device::St7789::PINS;
        St77916, "st77916",
            crate::device::qspi_panel::WireSt77916, crate::device::qspi_panel::resolve_st77916,
            &crate::device::St77916::PINS;
        Co5300, "co5300",
            crate::device::qspi_panel::WireCo5300, crate::device::qspi_panel::resolve_co5300,
            &crate::device::Co5300::PINS;
        SdCard, "sd_card",
            crate::device::sd_card::WireSdCard, crate::device::sd_card::resolve_sd_card,
            &crate::device::SdCard::PINS;
        Ssd1306, "ssd1306",
            crate::device::ssd1306::WireSsd1306, crate::device::ssd1306::resolve_ssd1306,
            &crate::device::Ssd1306::PINS;
        Sh1106, "sh1106",
            crate::device::ssd1306::WireSsd1306, crate::device::ssd1306::resolve_ssd1306,
            &crate::device::Ssd1306::PINS;
        Hd44780I2c, "hd44780_i2c",
            crate::device::hd44780_i2c::WireHd44780I2c, crate::device::hd44780_i2c::resolve_hd44780_i2c,
            &crate::device::Hd44780I2c::PINS;
        Hd44780, "hd44780",
            crate::device::hd44780::WireHd44780, crate::device::hd44780::resolve_hd44780,
            &crate::device::Hd44780::PINS;
        Cst816, "cst816",
            crate::device::cst816::WireCst816, crate::device::cst816::resolve_cst816,
            &crate::device::Cst816::PINS;
        Cst9217, "cst9217",
            crate::device::cst816::WireCst816, crate::device::cst9217::resolve_cst9217,
            &crate::device::Cst816::PINS;
        Dht22, "dht22",
            crate::device::dht22::WireDht22, crate::device::dht22::resolve_dht22,
            &crate::device::Dht22::PINS;
        Ds18b20, "ds18b20",
            crate::device::ds18b20::WireDs18b20, crate::device::ds18b20::resolve_ds18b20,
            &crate::device::Ds18b20::PINS;
        HcSr501, "hc_sr501",
            crate::device::hc_sr501::WireHcSr501, crate::device::hc_sr501::resolve_hc_sr501,
            &crate::device::HcSr501::PINS;
        Bmp280, "bmp280",
            crate::device::bmp280::WireBmp280, crate::device::bmp280::resolve_bmp280,
            &crate::device::Bmp280::PINS;
        Bme280, "bme280",
            crate::device::bmp280::WireBmp280, crate::device::bmp280::resolve_bme280,
            &crate::device::Bmp280::PINS;
        Mpu6050, "mpu6050",
            crate::device::mpu6050::WireMpu6050, crate::device::mpu6050::resolve_mpu6050,
            &crate::device::Mpu6050::PINS;
        Qmi8658, "qmi8658",
            crate::device::mpu6050::WireMpu6050, crate::device::qmi8658::resolve_qmi8658,
            &crate::device::Qmi8658::PINS;
        Axp2101, "axp2101",
            crate::device::axp2101::WireAxp2101, crate::device::axp2101::resolve_axp2101,
            &crate::device::Axp2101::PINS;
        Ds3231, "ds3231",
            crate::device::ds3231::WireDs3231, crate::device::ds3231::resolve_ds3231,
            &crate::device::Ds3231::PINS;
        Hx711, "hx711",
            crate::device::hx711::WireHx711, crate::device::hx711::resolve_hx711,
            &crate::device::Hx711::PINS;
        IrReceiver, "ir_receiver",
            crate::device::ir_receiver::WireIrReceiver,
            crate::device::ir_receiver::resolve_ir_receiver,
            &crate::device::IrReceiver::PINS;
        IrRemote, "ir_remote",
            crate::device::ir_remote::WireIrRemote,
            crate::device::ir_remote::resolve_ir_remote,
            &crate::device::IrRemote::PINS;
        Neo6m, "neo6m",
            crate::device::neo6m::WireNeo6m, crate::device::neo6m::resolve_neo6m,
            &crate::device::Neo6m::PINS;
        Esp32 required crate::mcu::Esp32::REQUIRED, "esp32",
            crate::mcu::esp32::WireEsp32, crate::mcu::esp32::resolve_esp32,
            &crate::mcu::Esp32::PINS;
        Esp32s3 required crate::mcu::Esp32s3::REQUIRED, "esp32s3",
            crate::mcu::esp32s3::WireEsp32s3, crate::mcu::esp32s3::resolve_esp32s3,
            &crate::mcu::Esp32s3::PINS;
        Ws2812 required crate::device::Ws2812::REQUIRED, "ws2812",
            crate::device::ws2812::WireWs2812, crate::device::ws2812::resolve_ws2812,
            &crate::device::Ws2812::PINS;
        PulsesReplay, "pulses_replay",
            crate::device::pulses_replay::WirePulsesReplay,
            crate::device::pulses_replay::resolve_pulses_replay,
            &crate::device::PulsesReplay::PINS;
        Hc595, "hc595",
            crate::device::hc595::WireHc595, crate::device::hc595::resolve_hc595,
            &crate::device::Hc595::PINS;
        Ahct125, "ahct125",
            crate::device::ahct125::WireAhct125, crate::device::ahct125::resolve_ahct125,
            &crate::device::Ahct125::PINS;
        Max7219, "max7219",
            crate::device::max7219::WireMax7219, crate::device::max7219::resolve_max7219,
            &crate::device::Max7219::PINS;
        Sg90, "sg90",
            crate::device::sg90::WireSg90, crate::device::sg90::resolve_sg90,
            &crate::device::Sg90::PINS;
        QuadratureEncoder, "quadrature_encoder",
            crate::device::quadrature_encoder::WireQuadratureEncoder,
            crate::device::quadrature_encoder::resolve_quadrature_encoder,
            &crate::device::QuadratureEncoder::PINS;
        DetentKnob, "detent_knob",
            crate::device::detent_knob::WireDetentKnob,
            crate::device::detent_knob::resolve_detent_knob,
            &crate::device::DetentKnob::PINS;
        HcSr04, "hc_sr04",
            crate::device::hc_sr04::WireHcSr04, crate::device::hc_sr04::resolve_hc_sr04,
            &crate::device::HcSr04::PINS;
        #[cfg(feature = "test-live")]
        TestLive, "test_live",
            crate::device::test_live::WireTestLive, crate::device::test_live::resolve_test_live,
            &crate::device::test_live::TestLive::PINS;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{KINDS, engine_kinds};

    #[test]
    fn every_kind_but_the_esp32s_atmega328p_and_ws2812_requires_all_its_pins() {
        for &(name, pins, required) in engine_kinds() {
            if name == "esp32" || name == "esp32s3" {
                assert_eq!(&pins[..required], ["VCC", "GND"]);
            } else if name == "atmega328p" {
                assert_eq!(&pins[required..], ["ADC6", "ADC7"]);
            } else if name == "ws2812" {
                assert_eq!(&pins[required..], ["DOUT"]);
            } else {
                assert_eq!(required, pins.len(), "`{name}`");
            }
        }
    }

    #[test]
    fn every_kind_has_a_unique_name_and_unique_pins() {
        let mut names = BTreeSet::new();
        for (name, pins, required) in KINDS {
            assert!(names.insert(name), "`{name}` is two rows");
            assert!(
                !pins.is_empty() || *name == "ir_remote",
                "`{name}` has no pins"
            );
            assert!(
                *required <= pins.len(),
                "`{name}` requires more pins than it has"
            );
            let unique: BTreeSet<_> = pins.iter().collect();
            assert_eq!(unique.len(), pins.len(), "`{name}` repeats a pin");
        }
    }
}
