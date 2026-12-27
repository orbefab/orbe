//! The HC-SR04 ultrasonic distance sensor, as a device.
//!
//! Every timing, range and electrical value cites:
//! - ElecFreaks, "Ultrasonic Ranging Module HC - SR04" (3 pp.),
//! - Cytron Technologies, "Product User's Manual - HC-SR04 Ultrasonic Sensor", V1.0 (May 2013),
//! - Handson Technology, "HC-SR04 Ultrasonic Sensor Module User Guide", V2.0 (SKU MDU-1014).
//!   This sheet describes a later 3.3–5 V revision; only its speed-of-sound figure and its
//!   idle-current bound are used here, and both agree with the 5 V module.
//!
//! No sheet states these; they are assumptions: the 200 us from `TRIG` falling to `ECHO` rising
//! (worked out from the 8-cycle 40 kHz burst), the shortest trigger of 9 us, the clamp below 2 cm,
//! the step to the 38 ms timeout just past 4.00 m, and the 4.05 V supply release.
//!
//! Operation:
//! 1. While powered (`VCC - GND >= 4.5 V`), `ECHO` drives low and the module draws 2 mA typical.
//! 2. A high pulse on `TRIG` of at least 9 us starts a measurement on its falling edge. A shorter
//!    high pulse is ignored and raises the `trigger_width` protocol warning.
//! 3. The module transmits an 8-cycle 40 kHz burst (200 us) while drawing 15 mA typical.
//! 4. At the end of the burst, the module samples its `distance` live input (in meters) and
//!    drives `ECHO` high:
//!    - For `distance > 4.0 m` (out of range): `ECHO` stays high for 38 ms (no-obstacle timeout).
//!    - For `distance < 0.02 m` (inside the 2 cm blanking zone): clamps to 2 cm.
//!    - For `0.02 m <= distance <= 4.0 m`: `ECHO` stays high for the acoustic round-trip time
//!      `2 * distance / 343.0 m/s`.
//! 5. When `ECHO` falls back to low, the sensor returns to idle (2 mA draw) and accepts the next
//!    trigger. Triggers arriving during an active burst or echo pulse are ignored.
//!
//! Speed of sound: the HC-SR04 module has no temperature sensor and performs no temperature
//! compensation; it simply reports acoustic round-trip flight time. The model uses the standard
//! dry-air speed of sound at 20 °C (`343.0 m/s`, Handson Technology V2.0 §5.3 p. 9) with no
//! `world.temperature` dependency.

use orbe_model::{Cx, Device, Draw, Drive, Drives, Error, Levels, Params, State, Stop, Time};

const US: u64 = 1_000_000;
const MS: u64 = 1_000 * US;

/// Watch index for `TRIG`.
pub const WATCH_TRIG: usize = 0;

/// Minimum operating supply `VCC = 4.50 V` (Cytron V1.0, §4.0 p. 6).
pub const MIN_SUPPLY_V: f64 = 4.5;
/// Supply-gate release threshold, 10% below `MIN_SUPPLY_V` (matching `ds18b20` and `ws2812`;
/// the datasheet specifies no separate brown-out release voltage).
pub const RELEASE_SUPPLY_V: f64 = 4.05;

/// Quiescent supply current `2 mA` typical (Cytron V1.0, §4.0 p. 6: 1.5 mA min, 2 mA typ,
/// 2.5 mA max; Handson Technology V2.0, §2 p. 3: < 2 mA).
pub const QUIESCENT_CURRENT_A: f64 = 2.0e-3;
/// Working supply current `15 mA` typical during ranging (ElecFreaks p. 1, Electric Parameter
/// table; Cytron V1.0, §4.0 p. 6: 10 mA min, 15 mA typ, 20 mA max).
pub const WORKING_CURRENT_A: f64 = 15.0e-3;

/// The shortest `TRIG` high pulse the sensor answers, an estimate. The sheets ask the user for
/// `10 us` (ElecFreaks p. 1–2; Cytron V1.0, §1.0 p. 3, §5.0 p. 7) and none says where the sensor
/// stops answering. A `delayMicroseconds(10)` that waits for ten counts of a 1 MHz clock, as
/// Arduino-ESP32 3.3.12's does (`esp32-hal-misc.c`), starts anywhere inside a count and so lasts
/// 9 us or more, and that is the sketch ESP32 guides give for this sensor.
pub const TRIGGER_MIN_PS: u64 = 9 * US;

/// Duration of the 8-cycle 40 kHz ultrasonic transmit burst before `ECHO` rises:
/// `8 / 40 kHz = 200 us`. The 8 cycles are in ElecFreaks p. 1–2 and Cytron V1.0 §5.0 p. 7; the
/// delay itself is worked out from them, not stated.
pub const BURST_PS: u64 = 200 * US;

/// Speed of sound in dry air at 20 °C: `343.0 m/s` (Handson Technology V2.0, §5.3 p. 9:
/// `0.0343 cm/us`; ElecFreaks p. 1–2 and Cytron V1.0 §5.0 p. 7 approximate this as `340 m/s`
/// and `us / 58`).
pub const SPEED_OF_SOUND_M_PER_S: f64 = 343.0;

/// Minimum measurable distance (receiver blanking floor): `2 cm = 0.02 m` (ElecFreaks p. 1,
/// Electric Parameter table; Cytron V1.0, §1.0 p. 3).
pub const MIN_RANGE_M: f64 = 0.02;

/// Maximum measurable distance: `4 m = 400 cm` (ElecFreaks p. 1, Electric Parameter table;
/// Cytron V1.0, §1.0 p. 3).
pub const MAX_RANGE_M: f64 = 4.0;

/// `ECHO` high pulse duration when no obstacle is within `MAX_RANGE_M`: `38 ms` (Cytron V1.0,
/// §5.0 p. 7 timing diagram: "38ms if no obstacle"). Handson V2.0's timing figure shows about
/// 36 ms for its later revision.
pub const TIMEOUT_PS: u64 = 38 * MS;

/// Computes the `ECHO` high-pulse duration in picoseconds for a target at `distance_m` meters.
///
/// - `distance_m > MAX_RANGE_M` (`4.0 m`): returns [`TIMEOUT_PS`] (`38 ms`).
/// - `distance_m < MIN_RANGE_M` (`0.02 m`): clamps to `MIN_RANGE_M` (blanking floor).
/// - `0.02 m <= distance_m <= 4.0 m`: returns `round(2 * distance_m / 343.0 * 1e12)`.
pub fn echo_width_ps(distance_m: f64) -> u64 {
    if distance_m > MAX_RANGE_M {
        return TIMEOUT_PS;
    }
    let clamped = distance_m.max(MIN_RANGE_M);
    let ps = (2.0 * clamped / SPEED_OF_SOUND_M_PER_S) * 1.0e12;
    ps.round() as u64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Burst { end: Time },
    Echo { end: Time },
}

/// The HC-SR04 device state. Fixed-size plain data (`Copy`) so checkpoint copies are a flat
/// memcpy with no heap allocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HcSr04 {
    powered: bool,
    trig_high: bool,
    trig_rise: Option<Time>,
    phase: Phase,
}

impl State for HcSr04 {}

impl HcSr04 {
    /// Builds an unpowered HC-SR04 at t = 0 (powered once the host supply gate crosses 4.5 V).
    pub const fn power_on() -> HcSr04 {
        HcSr04 {
            powered: false,
            trig_high: false,
            trig_rise: None,
            phase: Phase::Idle,
        }
    }
}

impl Device for HcSr04 {
    const INPUTS: &'static [&'static str] = &["distance"];
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    fn new(_params: &Params<'_>) -> Result<HcSr04, Error> {
        Ok(HcSr04::power_on())
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        if !self.powered {
            return None;
        }
        match self.phase {
            Phase::Idle => None,
            Phase::Burst { end } if end <= limit => {
                let width = echo_width_ps(cx.input(0));
                let echo_end = Time::from_ps(end.as_ps().saturating_add(width));
                self.phase = Phase::Echo { end: echo_end };
                Some(Stop {
                    at: end,
                    sample: false,
                    record: false,
                })
            }
            Phase::Echo { end } if end <= limit => {
                self.phase = Phase::Idle;
                Some(Stop {
                    at: end,
                    sample: false,
                    record: false,
                })
            }
            Phase::Burst { .. } | Phase::Echo { .. } => None,
        }
    }

    fn drive(&self) -> Drives {
        if !self.powered {
            return Drives::OFF;
        }
        let echo = match self.phase {
            Phase::Echo { .. } => Drive::High,
            Phase::Idle | Phase::Burst { .. } => Drive::Low,
        };
        Drives::new([echo])
    }

    fn draw(&self) -> Draw {
        let amps = match self.phase {
            Phase::Idle => QUIESCENT_CURRENT_A,
            Phase::Burst { .. } | Phase::Echo { .. } => WORKING_CURRENT_A,
        };
        Draw {
            amps,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    fn supply_released(&mut self) {
        self.powered = false;
        self.trig_high = false;
        self.trig_rise = None;
        self.phase = Phase::Idle;
    }

    fn supply_powered(&mut self, levels: Levels) {
        self.powered = true;
        self.trig_high = levels.high(WATCH_TRIG);
        self.trig_rise = None;
        self.phase = Phase::Idle;
    }

    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let high = levels.high(WATCH_TRIG);
        if !self.powered {
            self.trig_high = high;
            self.trig_rise = None;
            return;
        }
        if !self.trig_high && high {
            self.trig_rise = Some(at);
        } else if self.trig_high
            && !high
            && let Some(rise) = self.trig_rise.take()
        {
            let width = at.as_ps().saturating_sub(rise.as_ps());
            if width < TRIGGER_MIN_PS {
                cx.broke("trigger_width", at);
            } else if self.phase == Phase::Idle {
                let end = Time::from_ps(at.as_ps().saturating_add(BURST_PS));
                self.phase = Phase::Burst { end };
            }
        }
        self.trig_high = high;
    }
}
