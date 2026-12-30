//! Behavioural models of packaged parts, and the questions the loop asks a `Chip`.
//!
//! A file in this directory is one packaged part. `ne555` is a `Chip`. The others are their own
//! `Model` variants. Of those `relay` and `h_bridge` have a state, so each is a `Passive` too.
//!
//! This file is the dispatch. `kind` says whether a netlist `Chip` is passive or active, and
//! every `Chip` answers `unknowns` and `dc_paths` here. A passive `Chip` adds a `Passive`
//! variant, a `chip/<kind>.rs`, an arm in `passive`, and an arm in each function that takes
//! `Passive`. An active kind adds an `Active` variant and its arm in `active::chip`. A device in
//! `device/` builds an `active::Core::Device` and adds its row to `Model::device`. A
//! microcontroller builds an `active::Core::Mcu` and adds its row to the table in `mcu/mod.rs`.
//! The relay and the bridge answer `unknowns` and `dc_paths` as elements.

use crate::device::{
    Ahct125, Axp2101, Bmp280, Co5300, Cst816, DetentKnob, Dht22, Ds18b20, Ds3231, Hc595, HcSr04,
    Hd44780, Hd44780I2c, Hx711, IrReceiver, IrRemote, Max7219, Mpu6050, Neo6m, PulsesReplay,
    Qmi8658, QuadratureEncoder, Sg90, SpiReplay, Ssd1306, St7789, St77916, Ws2812,
};
use crate::mcu::{Atmega328p, Esp32, Esp32s3};
use crate::netlist::{NetId, PartId};
use orbe_model::Time;

use crate::netlist::Chip;
use crate::netlist::Model;

pub(crate) mod analog_temp_sensor;
pub(crate) mod dc_motor;
pub(crate) mod h_bridge;
pub(crate) mod ne555;
pub(crate) mod op_amp;
pub(crate) mod regulator;
pub(crate) mod relay;

pub use analog_temp_sensor::AnalogTempSensor;
pub use dc_motor::DcMotor;
pub use h_bridge::HBridge;
pub use ne555::{Discharge, Ne555};
pub use op_amp::{InputsInRange, OpAmp};
pub use regulator::LinearRegulator;
pub use relay::Relay;

/// `sp(x) = ln(1 + e^x)`, the smooth step of a soft limit, branched so `exp` is never of a
/// positive overflow.
pub(crate) fn softplus(x: f64) -> f64 {
    if x > 0.0 {
        x + libm::log1p(libm::exp(-x))
    } else {
        libm::log1p(libm::exp(x))
    }
}

/// `1 / (1 + e^-x)`, the derivative of [`softplus`], branched the same way.
pub(crate) fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + libm::exp(-x))
    } else {
        let e = libm::exp(x);
        e / (1.0 + e)
    }
}

use crate::active::SupplyGate;
use crate::logic::Level;

use crate::mna::{Layout, Stamp, Unknowns};
use crate::watch::Watch;

/// A passive chip's discrete state, or an active chip's supply gate. A value, replaced at an
/// accepted time and never mutated. The loop restarts whenever what the stamp reads of a state
/// changes, which [`State::code`] tells. A chip with memory that leaves its drive alone is an
/// active chip, `active::Chip`, whose restart compares only its drive image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Ne555(ne555::State),
    Relay(relay::State),
    HBridge(h_bridge::State),
    /// Whether an active chip's supply powers its outputs, which its stamp reads.
    Supply(SupplyGate),
}

impl State {
    /// A number that tells what the stamp reads of this state from every other. Two states of one
    /// chip with one code stamp the same.
    pub(crate) fn code(self) -> u64 {
        match self {
            State::Ne555(state) => u64::from(state.latch == Level::High),
            State::Relay(state) => 2 + u64::from(state.contact == crate::netlist::Contact::Closed),
            State::Supply(gate) => 4 + u64::from(gate.on) + 2 * u64::from(gate.loads),
            State::HBridge(state) => 8 + state.code(),
        }
    }

    /// Whether the stamps of `before` and `after` are the same, chip by chip.
    pub(crate) fn same_stamps(before: &[State], after: &[State]) -> bool {
        (before.iter().zip(after)).all(|(before, after)| before.code() == after.code())
    }

    /// When it changes by itself next, with no watch flipping.
    pub(crate) fn next_due(self) -> Option<Time> {
        match self {
            State::HBridge(state) => state.next_due(),
            State::Ne555(_) | State::Relay(_) | State::Supply(_) => None,
        }
    }
}

pub(crate) enum Kind<'n> {
    Passive(Passive<'n>),
    Active(Active<'n>),
}

/// A chip whose state changes only where the loop lands: where a watch flips, or a due time.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Passive<'n> {
    Ne555(&'n Ne555),
    Relay(&'n Relay),
    HBridge(&'n HBridge),
}

/// A chip whose core runs on the circuit's clock, as an `active::Chip`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Active<'n> {
    Atmega328p(&'n Atmega328p),
    SpiReplay(&'n SpiReplay),
    St7789(&'n St7789),
    /// An `ili9341`, whose part has an `st7789`'s fields.
    Ili9341(&'n St7789),
    /// A `gc9a01`, whose part has an `st7789`'s fields.
    Gc9a01(&'n St7789),
    St77916(&'n St77916),
    Co5300(&'n Co5300),
    SdCard(&'n crate::device::SdCard),
    Ssd1306(&'n Ssd1306),
    /// An `sh1106`, whose part has an `ssd1306`'s fields.
    Sh1106(&'n Ssd1306),
    Hd44780I2c(&'n Hd44780I2c),
    Hd44780(&'n Hd44780),
    Cst816(&'n Cst816),
    /// A `cst9217`, whose part has a `cst816`'s fields.
    Cst9217(&'n Cst816),
    Dht22(&'n Dht22),
    Ds18b20(&'n Ds18b20),
    HcSr501(&'n crate::device::HcSr501),
    Bmp280(&'n Bmp280),
    /// A BME280, which has a BMP280's pins and fields.
    Bme280(&'n Bmp280),
    Mpu6050(&'n Mpu6050),
    Qmi8658(&'n Qmi8658),
    Axp2101(&'n Axp2101),
    Ds3231(&'n Ds3231),
    Hx711(&'n Hx711),
    IrReceiver(&'n IrReceiver),
    IrRemote(&'n IrRemote),
    Neo6m(&'n Neo6m),
    Hc595(&'n Hc595),
    Ahct125(&'n Ahct125),
    HcSr04(&'n HcSr04),
    Max7219(&'n Max7219),
    Esp32(&'n Esp32),
    Esp32s3(&'n Esp32s3),
    Ws2812(&'n Ws2812),
    PulsesReplay(&'n PulsesReplay),
    Sg90(&'n Sg90),
    QuadratureEncoder(&'n QuadratureEncoder),
    DetentKnob(&'n DetentKnob),
    #[cfg(any(test, feature = "test-live"))]
    TestLive(&'n crate::device::test_live::TestLive),
}

pub(crate) fn kind(chip: &Chip) -> Kind<'_> {
    match chip {
        Chip::Ne555(ne555) => Kind::Passive(Passive::Ne555(ne555)),
        Chip::Atmega328p(mcu) => Kind::Active(Active::Atmega328p(mcu)),
        Chip::SpiReplay(replay) => Kind::Active(Active::SpiReplay(replay)),
        Chip::St7789(panel) => Kind::Active(Active::St7789(panel)),
        Chip::Ili9341(panel) => Kind::Active(Active::Ili9341(panel)),
        Chip::Gc9a01(panel) => Kind::Active(Active::Gc9a01(panel)),
        Chip::St77916(panel) => Kind::Active(Active::St77916(panel)),
        Chip::Co5300(panel) => Kind::Active(Active::Co5300(panel)),
        Chip::SdCard(card) => Kind::Active(Active::SdCard(card)),
        Chip::Ssd1306(panel) => Kind::Active(Active::Ssd1306(panel)),
        Chip::Sh1106(panel) => Kind::Active(Active::Sh1106(panel)),
        Chip::Hd44780I2c(panel) => Kind::Active(Active::Hd44780I2c(panel)),
        Chip::Hd44780(panel) => Kind::Active(Active::Hd44780(panel)),
        Chip::Cst816(dev) => Kind::Active(Active::Cst816(dev)),
        Chip::Cst9217(dev) => Kind::Active(Active::Cst9217(dev)),
        Chip::Dht22(dev) => Kind::Active(Active::Dht22(dev)),
        Chip::Ds18b20(dev) => Kind::Active(Active::Ds18b20(dev)),
        Chip::HcSr501(dev) => Kind::Active(Active::HcSr501(dev)),
        Chip::Bmp280(dev) => Kind::Active(Active::Bmp280(dev)),
        Chip::Bme280(dev) => Kind::Active(Active::Bme280(dev)),
        Chip::Mpu6050(dev) => Kind::Active(Active::Mpu6050(dev)),
        Chip::Qmi8658(dev) => Kind::Active(Active::Qmi8658(dev)),
        Chip::Axp2101(dev) => Kind::Active(Active::Axp2101(dev)),
        Chip::Ds3231(dev) => Kind::Active(Active::Ds3231(dev)),
        Chip::Hx711(dev) => Kind::Active(Active::Hx711(dev)),
        Chip::IrReceiver(dev) => Kind::Active(Active::IrReceiver(dev)),
        Chip::IrRemote(dev) => Kind::Active(Active::IrRemote(dev)),
        Chip::Neo6m(dev) => Kind::Active(Active::Neo6m(dev)),
        Chip::Hc595(dev) => Kind::Active(Active::Hc595(dev)),
        Chip::Ahct125(dev) => Kind::Active(Active::Ahct125(dev)),
        Chip::HcSr04(dev) => Kind::Active(Active::HcSr04(dev)),
        Chip::Max7219(dev) => Kind::Active(Active::Max7219(dev)),
        Chip::Esp32(mcu) => Kind::Active(Active::Esp32(mcu)),
        Chip::Esp32s3(mcu) => Kind::Active(Active::Esp32s3(mcu)),
        Chip::Ws2812(chain) => Kind::Active(Active::Ws2812(chain)),
        Chip::PulsesReplay(replay) => Kind::Active(Active::PulsesReplay(replay)),
        Chip::Sg90(dev) => Kind::Active(Active::Sg90(dev)),
        Chip::QuadratureEncoder(dev) => Kind::Active(Active::QuadratureEncoder(dev)),
        Chip::DetentKnob(dev) => Kind::Active(Active::DetentKnob(dev)),
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(dev) => Kind::Active(Active::TestLive(dev)),
    }
}

/// The passive chip a part is, a passive `Chip`, a relay or a bridge. The layout gives each one a
/// slot.
pub(crate) fn passive(model: &Model) -> Option<Passive<'_>> {
    match model {
        Model::Chip(chip) => match kind(chip) {
            Kind::Passive(passive) => Some(passive),
            Kind::Active(_) => None,
        },
        Model::Relay(relay) => Some(Passive::Relay(relay)),
        Model::HBridge(bridge) => Some(Passive::HBridge(bridge)),
        _ => None,
    }
}

/// The 555's one internal node is its lower ladder node. An active chip stamps only between
/// its own pins, so it has none.
pub(crate) fn unknowns(chip: &Chip) -> Unknowns {
    match chip {
        Chip::Ne555(_) => Unknowns {
            internal_nodes: 1,
            ..Unknowns::default()
        },
        Chip::Atmega328p(_)
        | Chip::SpiReplay(_)
        | Chip::St7789(_)
        | Chip::Ili9341(_)
        | Chip::Gc9a01(_)
        | Chip::St77916(_)
        | Chip::Co5300(_)
        | Chip::SdCard(_)
        | Chip::Ssd1306(_)
        | Chip::Sh1106(_)
        | Chip::Hd44780I2c(_)
        | Chip::Hd44780(_)
        | Chip::Cst816(_)
        | Chip::Cst9217(_)
        | Chip::Dht22(_)
        | Chip::Ds18b20(_)
        | Chip::HcSr501(_)
        | Chip::Bmp280(_)
        | Chip::Bme280(_)
        | Chip::Mpu6050(_)
        | Chip::Qmi8658(_)
        | Chip::Axp2101(_)
        | Chip::Ds3231(_)
        | Chip::Hx711(_)
        | Chip::IrReceiver(_)
        | Chip::IrRemote(_)
        | Chip::Neo6m(_)
        | Chip::Hc595(_)
        | Chip::Ahct125(_)
        | Chip::HcSr04(_)
        | Chip::Max7219(_)
        | Chip::Esp32(_)
        | Chip::Esp32s3(_)
        | Chip::Ws2812(_)
        | Chip::PulsesReplay(_)
        | Chip::Sg90(_)
        | Chip::QuadratureEncoder(_)
        | Chip::DetentKnob(_) => Unknowns::default(),
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => Unknowns::default(),
    }
}

/// Whether its stamp reads the Newton iterate. The NE555 stamps from its held state, and an
/// active chip from its core's drive image. A Newton call changes neither.
pub(crate) fn reads_iterate(chip: &Chip) -> bool {
    match chip {
        Chip::Ne555(_)
        | Chip::Atmega328p(_)
        | Chip::SpiReplay(_)
        | Chip::St7789(_)
        | Chip::Ili9341(_)
        | Chip::Gc9a01(_)
        | Chip::St77916(_)
        | Chip::Co5300(_)
        | Chip::SdCard(_)
        | Chip::Ssd1306(_)
        | Chip::Sh1106(_)
        | Chip::Hd44780I2c(_)
        | Chip::Hd44780(_)
        | Chip::Cst816(_)
        | Chip::Cst9217(_)
        | Chip::Dht22(_)
        | Chip::Ds18b20(_)
        | Chip::HcSr501(_)
        | Chip::Bmp280(_)
        | Chip::Bme280(_)
        | Chip::Mpu6050(_)
        | Chip::Qmi8658(_)
        | Chip::Axp2101(_)
        | Chip::Ds3231(_)
        | Chip::Hx711(_)
        | Chip::IrReceiver(_)
        | Chip::IrRemote(_)
        | Chip::Neo6m(_)
        | Chip::Hc595(_)
        | Chip::Ahct125(_)
        | Chip::HcSr04(_)
        | Chip::Max7219(_)
        | Chip::Esp32(_)
        | Chip::Esp32s3(_)
        | Chip::Ws2812(_)
        | Chip::PulsesReplay(_)
        | Chip::Sg90(_)
        | Chip::QuadratureEncoder(_)
        | Chip::DetentKnob(_) => false,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => false,
    }
}

/// Before the operating point settles it.
pub(crate) fn power_on(chip: Passive<'_>) -> State {
    match chip {
        Passive::Ne555(_) => State::Ne555(ne555::POWER_ON),
        Passive::Relay(_) => State::Relay(relay::POWER_ON),
        Passive::HBridge(_) => State::HBridge(h_bridge::POWER_ON),
    }
}

/// Its watches, in an order the chip owns. A watch reads node voltages, never a branch current.
pub(crate) fn watches(chip: Passive<'_>, part: PartId, layout: &Layout) -> Vec<Watch> {
    match chip {
        Passive::Ne555(ne555) => ne555::watches(ne555, layout.internal(part, 0)),
        Passive::Relay(relay) => relay::watches(relay, layout.internal(part, 0)),
        Passive::HBridge(bridge) => h_bridge::watches(bridge),
    }
}

pub(crate) fn stamp(chip: Passive<'_>, state: State, stamp: &mut Stamp<'_>) {
    match (chip, state) {
        (Passive::Ne555(ne555), State::Ne555(state)) => ne555::stamp(ne555, state, stamp),
        (Passive::Relay(relay), State::Relay(state)) => relay::stamp(relay, state, stamp),
        (Passive::HBridge(bridge), State::HBridge(state)) => {
            h_bridge::stamp(bridge, &state, stamp);
        }
        (Passive::Ne555(_) | Passive::Relay(_) | Passive::HBridge(_), _) => {
            unreachable!("a chip's state is its own kind's")
        }
    }
}

/// The next state from its watches' levels just before and just after `at`, which is `None` at
/// the operating point, where every delay has passed. Pure. Only a bridge reads `at` and
/// `before`.
pub(crate) fn react(
    chip: Passive<'_>,
    state: &State,
    at: Option<Time>,
    before: &[bool],
    after: &[bool],
) -> State {
    match (chip, state) {
        (Passive::Ne555(_), State::Ne555(state)) => State::Ne555(ne555::react(*state, after)),
        (Passive::Relay(_), State::Relay(_)) => State::Relay(relay::react(after)),
        (Passive::HBridge(bridge), State::HBridge(state)) => {
            State::HBridge(h_bridge::react(bridge, *state, at, before, after))
        }
        (Passive::Ne555(_) | Passive::Relay(_) | Passive::HBridge(_), _) => {
            unreachable!("a chip's state is its own kind's")
        }
    }
}

/// Its logic signals, by name in name order.
pub(crate) fn signals(chip: Passive<'_>) -> &'static [&'static str] {
    match chip {
        Passive::Ne555(_) => &ne555::SIGNALS,
        Passive::Relay(_) => &relay::SIGNALS,
        Passive::HBridge(_) => &h_bridge::SIGNALS,
    }
}

/// Its signals' levels, in `signals` order.
pub(crate) fn levels(chip: Passive<'_>, state: &State, watched: &[bool]) -> Vec<Level> {
    match (chip, state) {
        (Passive::Ne555(_), State::Ne555(state)) => ne555::levels(*state, watched).to_vec(),
        (Passive::Relay(_), State::Relay(state)) => relay::levels(*state).to_vec(),
        (Passive::HBridge(_), State::HBridge(_)) => h_bridge::levels(watched).to_vec(),
        (Passive::Ne555(_) | Passive::Relay(_) | Passive::HBridge(_), _) => {
            unreachable!("a chip's state is its own kind's")
        }
    }
}

/// The pin pairs it joins at DC, for `net.floating`: the union over every state. A pair that
/// some state opens, such as a high-impedance output, is still listed, so a net reached only
/// through it is not reported floating while it is open.
pub(crate) fn dc_paths(chip: &Chip) -> &'static [(usize, usize)] {
    match chip {
        Chip::Ne555(_) => &ne555::DC_PATHS,
        Chip::Atmega328p(_) => &crate::mcu::atmega328p::DC_PATHS,
        Chip::SpiReplay(_) => &crate::device::spi_replay::DC_PATHS,
        Chip::St7789(_) | Chip::Ili9341(_) | Chip::Gc9a01(_) => &crate::device::tft::DC_PATHS,
        Chip::St77916(_) | Chip::Co5300(_) => &crate::device::qspi_panel::DC_PATHS,
        Chip::SdCard(_) => &crate::device::sd_card::DC_PATHS,
        Chip::Ssd1306(_) | Chip::Sh1106(_) => &crate::device::ssd1306::DC_PATHS,
        Chip::Hd44780I2c(_) => &crate::device::hd44780_i2c::DC_PATHS,
        Chip::Hd44780(_) => &crate::device::hd44780::DC_PATHS,
        Chip::Cst816(_) => &crate::device::cst816::DC_PATHS,
        Chip::Cst9217(_) => &crate::device::cst9217::DC_PATHS,
        Chip::Dht22(_) => &crate::device::dht22::DC_PATHS,
        Chip::Ds18b20(_) => &crate::device::ds18b20::DC_PATHS,
        Chip::HcSr501(_) => &crate::device::hc_sr501::DC_PATHS,
        Chip::Bmp280(_) | Chip::Bme280(_) => &crate::device::bmp280::DC_PATHS,
        Chip::Mpu6050(_) => &crate::device::mpu6050::DC_PATHS,
        Chip::Qmi8658(_) => &crate::device::qmi8658::DC_PATHS,
        Chip::Axp2101(_) => &crate::device::axp2101::DC_PATHS,
        Chip::Ds3231(_) => &crate::device::ds3231::DC_PATHS,
        Chip::Hx711(_) => &crate::device::hx711::DC_PATHS,
        Chip::IrReceiver(_) => &crate::device::ir_receiver::DC_PATHS,
        Chip::IrRemote(_) => &crate::device::ir_remote::DC_PATHS,
        Chip::Neo6m(_) => &crate::device::neo6m::DC_PATHS,
        Chip::Hc595(_) => &crate::device::hc595::DC_PATHS,
        Chip::Ahct125(_) => &crate::device::ahct125::DC_PATHS,
        Chip::HcSr04(_) => &crate::device::hc_sr04::DC_PATHS,
        Chip::Max7219(_) => &crate::device::max7219::DC_PATHS,
        Chip::Esp32(mcu) => crate::mcu::esp32::dc_paths(mcu),
        Chip::Esp32s3(mcu) => crate::mcu::esp32s3::dc_paths(mcu),
        Chip::Ws2812(chain) => crate::device::ws2812::dc_paths(chain),
        Chip::PulsesReplay(_) => &crate::device::pulses_replay::DC_PATHS,
        Chip::Sg90(_) => &crate::device::sg90::DC_PATHS,
        Chip::QuadratureEncoder(_) => &crate::device::quadrature_encoder::DC_PATHS,
        Chip::DetentKnob(_) => &crate::device::detent_knob::DC_PATHS,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => &crate::device::test_live::DC_PATHS,
    }
}

/// The chip's operating temperature range and the supply pins that power it, each with its
/// ground. `None` when its part rates no temperature.
pub(crate) fn temperature_rating(
    chip: &Chip,
) -> Option<(&crate::netlist::TemperatureRange, Vec<(NetId, NetId)>)> {
    match chip {
        Chip::Dht22(dev) => Some((dev.temperature()?, dev.supplies())),
        Chip::Ds18b20(dev) => Some((dev.temperature()?, dev.supplies())),
        Chip::Bmp280(dev) | Chip::Bme280(dev) => {
            Some((dev.ratings.temperature.as_ref()?, dev.supplies()))
        }
        Chip::Mpu6050(dev) => Some((dev.ratings.temperature.as_ref()?, dev.supplies())),
        Chip::Qmi8658(dev) => Some((dev.ratings.temperature.as_ref()?, dev.supplies())),
        Chip::Axp2101(dev) => Some((dev.ratings.temperature.as_ref()?, dev.supplies())),
        Chip::Ds3231(dev) => Some((dev.ratings.temperature.as_ref()?, dev.supplies())),
        Chip::Atmega328p(_)
        | Chip::Esp32(_)
        | Chip::Esp32s3(_)
        | Chip::HcSr501(_)
        | Chip::Hx711(_)
        | Chip::IrReceiver(_)
        | Chip::IrRemote(_)
        | Chip::Neo6m(_)
        | Chip::Hc595(_)
        | Chip::Ahct125(_)
        | Chip::HcSr04(_)
        | Chip::Max7219(_)
        | Chip::Ssd1306(_)
        | Chip::Sh1106(_)
        | Chip::Hd44780I2c(_)
        | Chip::Hd44780(_)
        | Chip::Ws2812(_)
        | Chip::Sg90(_)
        | Chip::QuadratureEncoder(_)
        | Chip::DetentKnob(_)
        | Chip::Cst816(_)
        | Chip::Cst9217(_)
        | Chip::St7789(_)
        | Chip::Ili9341(_)
        | Chip::Gc9a01(_)
        | Chip::St77916(_)
        | Chip::Co5300(_)
        | Chip::SdCard(_)
        | Chip::Ne555(_)
        | Chip::SpiReplay(_)
        | Chip::PulsesReplay(_) => None,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => None,
    }
}

/// Each logic input of `chip` whose threshold gives where a typical part switches, so its
/// guaranteed band is checked. A microcontroller's pins are left out, since a pin it reads
/// as analog sits between the levels by design, and the netlist does not say which it reads.
pub(crate) fn input_bands(chip: &Chip) -> Vec<crate::inputs::Band> {
    use crate::device;
    match chip {
        Chip::Bmp280(dev) | Chip::Bme280(dev) => device::bmp280::input_bands(dev),
        Chip::Mpu6050(dev) => device::mpu6050::input_bands(dev),
        Chip::Qmi8658(dev) => device::qmi8658::input_bands(dev),
        Chip::Ds3231(dev) => device::ds3231::input_bands(dev),
        Chip::Hx711(dev) => device::hx711::input_bands(dev),
        Chip::Neo6m(dev) => device::neo6m::input_bands(dev),
        Chip::Hc595(dev) => device::hc595::input_bands(dev),
        Chip::Ahct125(dev) => device::ahct125::input_bands(dev),
        Chip::HcSr04(dev) => device::hc_sr04::input_bands(dev),
        Chip::Max7219(dev) => device::max7219::input_bands(dev),
        Chip::Ssd1306(dev) | Chip::Sh1106(dev) => device::ssd1306::input_bands(dev),
        Chip::Hd44780I2c(dev) => device::hd44780_i2c::input_bands(dev),
        Chip::Hd44780(dev) => device::hd44780::input_bands(dev),
        Chip::Ws2812(chain) => device::ws2812::input_bands(chain),
        Chip::Dht22(dev) => device::dht22::input_bands(dev),
        Chip::Ds18b20(dev) => device::ds18b20::input_bands(dev),
        Chip::Sg90(dev) => device::sg90::input_bands(dev),
        Chip::Cst816(dev) | Chip::Cst9217(dev) => device::cst816::input_bands(dev),
        Chip::St7789(panel) | Chip::Ili9341(panel) | Chip::Gc9a01(panel) => {
            device::tft::input_bands(panel)
        }
        Chip::St77916(panel) => device::qspi_panel::input_bands(panel),
        Chip::Co5300(panel) => device::qspi_panel::input_bands(panel),
        Chip::SdCard(card) => device::sd_card::input_bands(card),
        Chip::Atmega328p(_)
        | Chip::Esp32(_)
        | Chip::Esp32s3(_)
        | Chip::HcSr501(_)
        | Chip::IrReceiver(_)
        | Chip::IrRemote(_)
        | Chip::Axp2101(_)
        | Chip::QuadratureEncoder(_)
        | Chip::DetentKnob(_)
        | Chip::Ne555(_)
        | Chip::SpiReplay(_)
        | Chip::PulsesReplay(_) => Vec::new(),
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => Vec::new(),
    }
}

/// Whether the chip's module has a diode in series with its supply pin, so a reversed supply
/// leaves it off and does not harm it.
pub(crate) fn blocks_reversed_supply(chip: &Chip) -> bool {
    matches!(chip, Chip::HcSr501(_))
}

/// The ratings a chip puts on its package pins, or `None` for a chip whose part rates none.
pub(crate) fn pin_ratings(chip: &Chip) -> Option<crate::ratings::PinRatings> {
    match chip {
        Chip::Atmega328p(mcu) => crate::mcu::atmega328p::pin_ratings(mcu),
        Chip::Esp32(mcu) => mcu.pin_ratings(),
        Chip::Esp32s3(mcu) => mcu.pin_ratings(),
        Chip::Bmp280(dev) | Chip::Bme280(dev) => crate::device::bmp280::pin_ratings(dev),
        Chip::Mpu6050(dev) => crate::device::mpu6050::pin_ratings(dev),
        Chip::Qmi8658(dev) => crate::device::qmi8658::pin_ratings(dev),
        Chip::Axp2101(dev) => crate::device::axp2101::pin_ratings(dev),
        Chip::Ds3231(dev) => crate::device::ds3231::pin_ratings(dev),
        Chip::Hx711(dev) => crate::device::hx711::pin_ratings(dev),
        Chip::IrReceiver(dev) => crate::device::ir_receiver::pin_ratings(dev),
        Chip::IrRemote(_) => None,
        Chip::Neo6m(dev) => crate::device::neo6m::pin_ratings(dev),
        Chip::Hc595(dev) => crate::device::hc595::pin_ratings(dev),
        Chip::Ahct125(dev) => crate::device::ahct125::pin_ratings(dev),
        Chip::HcSr04(dev) => crate::device::hc_sr04::pin_ratings(dev),
        Chip::Max7219(dev) => crate::device::max7219::pin_ratings(dev),
        Chip::Ssd1306(dev) | Chip::Sh1106(dev) => crate::device::ssd1306::pin_ratings(dev),
        Chip::Hd44780I2c(dev) => crate::device::hd44780_i2c::pin_ratings(dev),
        Chip::Hd44780(dev) => crate::device::hd44780::pin_ratings(dev),
        Chip::Ws2812(chain) => crate::device::ws2812::pin_ratings(chain),
        Chip::Dht22(dev) => crate::device::dht22::pin_ratings(dev),
        Chip::Ds18b20(dev) => crate::device::ds18b20::pin_ratings(dev),
        Chip::HcSr501(dev) => crate::device::hc_sr501::pin_ratings(dev),
        Chip::Sg90(dev) => crate::device::sg90::pin_ratings(dev),
        Chip::QuadratureEncoder(dev) => crate::device::quadrature_encoder::pin_ratings(dev),
        Chip::DetentKnob(dev) => crate::device::detent_knob::pin_ratings(dev),
        Chip::Cst816(dev) | Chip::Cst9217(dev) => crate::device::cst816::pin_ratings(dev),
        Chip::St7789(panel) | Chip::Ili9341(panel) | Chip::Gc9a01(panel) => {
            crate::device::tft::pin_ratings(panel)
        }
        Chip::St77916(panel) => crate::device::qspi_panel::pin_ratings(panel),
        Chip::Co5300(panel) => crate::device::qspi_panel::pin_ratings(panel),
        Chip::SdCard(card) => crate::device::sd_card::pin_ratings(card),
        Chip::Ne555(chip) => ne555::pin_ratings(chip),
        Chip::SpiReplay(_) | Chip::PulsesReplay(_) => None,
        #[cfg(any(test, feature = "test-live"))]
        Chip::TestLive(_) => None,
    }
}
