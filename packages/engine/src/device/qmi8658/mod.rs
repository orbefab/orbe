//! The `qmi8658` motion sensor part. Its device sits beside the MPU-6050's, in
//! `mpu6050/qmi8658.rs`: the registers, the samples and `INT1` and `INT2`. Its fields, its live
//! inputs and most of its electrical side are those of the [`mpu6050`](super::mpu6050), and this
//! file holds what differs: `CS`, the two interrupt pins, the pull-ups on `SA0` and `CS`, and the
//! address, which is 0x6B with `SA0` low and 0x6A with `SA0` high or open.

#[cfg(test)]
mod tests;

use orbe_model::{Device, Fields};

use super::mpu6050::model::qmi8658 as model;
use super::mpu6050::{self, AD0, GND, MotionSensor, SCL, SDA, VLOGIC, WireMpu6050};
use super::{InputSpec, Row};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output};
use crate::netlist::PartId;
use crate::netlist::json::ParseCtx;
use crate::ratings::PinRatings;

const CS: usize = 6;
const INT1: usize = 7;
const INT2: usize = 8;

/// `CS` low is SPI, which holds the bus out of I2C. So does a supply below its minimum.
const BUS: Bus = Bus {
    address: model::ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: Some(model::WATCH_CS),
    address_high: Some((model::WATCH_SA0, model::ADDRESS_HIGH)),
    power: &[model::WATCH_VDD_MIN, model::WATCH_VDDIO_MIN],
};

/// `SDA` can pull to `GND`, each interrupt pin to both rails, and `SA0` and `CS` have a pull-up.
pub(crate) const DC_PATHS: [(usize, usize); 7] = [
    (SDA, GND),
    (INT1, VLOGIC),
    (INT1, GND),
    (INT2, VLOGIC),
    (INT2, GND),
    (AD0, VLOGIC),
    (CS, VLOGIC),
];

/// Over the widest full-scale range, ±2048 °/s (QMI8658A Rev A, 1.1).
const INPUTS: [InputSpec; 6] = mpu6050::inputs(2048.0);

/// No events. Six live inputs, and the world's temperature.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::Qmi8658::INPUTS);

/// A QMI8658 six-axis motion sensor, an [`Mpu6050`](super::Mpu6050) in its fields. It is an I2C
/// target at 0x6B when `SA0` is low and at 0x6A when `SA0` is high or open. `CS` low is SPI, and
/// the part does not answer on I2C then. `INT1` and `INT2` drive both ways through `low_resistance`
/// once the firmware turns them on. It reads its inputs through `input_threshold`, fractions of
/// `VDDIO`.
pub type Qmi8658 = MotionSensor<9>;

impl Qmi8658 {
    pub const PINS: [&'static str; 9] = [
        "VDD", "VDDIO", "GND", "SCL", "SDA", "SA0", "CS", "INT1", "INT2",
    ];
}

pub(crate) fn chip(part: PartId, dev: &Qmi8658) -> Chip {
    let core = Core::Device(Box::new(Native::new(
        model::Qmi8658::new(&Fields::NONE).expect("a qmi8658 takes no params"),
        Engine::new(BUS),
        model::OUTPUTS,
    )));
    let supplies = [(model::VDD_MIN_V, model::VDD_RELEASE_V); 2];
    let mut chip = mpu6050::chip_of(part, dev, &Qmi8658::PINS, supplies, core);
    // After `SDA`, in the order of the device's outputs.
    for (pin, pull_up) in [
        (INT1, None),
        (INT2, None),
        (AD0, Some(model::PULL_UP_OHM)),
        (CS, Some(model::PULL_UP_OHM)),
    ] {
        chip.outputs.push(Output {
            pin: dev.pins[pin],
            pull_up,
            ..chip.outputs[0].clone()
        });
    }
    chip.watches.push(mpu6050::watch(dev, CS));
    chip.signals.push((Qmi8658::PINS[CS], model::WATCH_CS));
    chip.signals.sort_unstable();
    chip
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Qmi8658) -> Vec<crate::inputs::Band> {
    mpu6050::bands_of(dev, &Qmi8658::PINS, [SCL, SDA, AD0, CS])
}

/// `VDD` and `VDDIO` use `supply_voltage` over `GND`, and the other pins `pin_margin` over `VDDIO`.
/// Every pin but `GND` also uses `pin_margin` below `GND`.
pub(crate) fn pin_ratings(dev: &Qmi8658) -> Option<PinRatings> {
    let outputs = [SDA, INT1, INT2].map(|pin| Qmi8658::PINS[pin]);
    let names = &Qmi8658::PINS;
    Some(mpu6050::ratings_of(dev, names, VLOGIC, outputs.to_vec()))
}

pub(crate) fn resolve_qmi8658(ctx: ParseCtx<'_>, wire: WireMpu6050) -> Option<Qmi8658> {
    mpu6050::resolve(ctx, wire, Qmi8658::PINS, &INPUTS, model::Qmi8658::WORLD)
}
