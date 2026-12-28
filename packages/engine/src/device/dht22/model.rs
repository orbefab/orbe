//! The DHT22, also sold as the AM2302, as a device: a temperature and humidity sensor that
//! answers a host's start pulse on one open-drain line with 40 bits.
//!
//! Every time is the typical of Aosong's AM2302 product manual, version 1.1, table 6, "single
//! bus signal characteristics", unless a constant says otherwise. A read goes:
//!
//! 1. The host pulls the line low for at least `Tbe`, 0.8 ms, and releases it.
//! 2. `Tgo`, 30 us, after the line rises, the sensor pulls it low for `Trel`, 80 us, and
//!    releases it for `Treh`, 80 us.
//! 3. Each of 40 bits, most significant first, is low for `TLOW`, 50 us, then released for
//!    `TH0`, 26 us, for a 0, or `TH1`, 70 us, for a 1.
//! 4. The sensor pulls the line low for `Ten`, 50 us, and releases it.
//!
//! The bits are humidity, then temperature, each 16 bits of tenths, then a checksum byte, the
//! low 8 bits of the sum of the other four bytes (table 5). Temperature's top bit is its sign,
//! and the 15 below it are the magnitude (table 5, and the -10.1 C example after it).
//!
//! The manual's note under figure 6 says a read sends the last measurement, and section 7.3
//! says the end of each reply starts the next one. So a read sends what the sensor measured at
//! the end of the read before, and the first read sends what it measured during its warm-up
//! after power-on (section 7.4, step 1). The sensor reads the world at those times, and its
//! measuring current runs on for [`MEASURING_PS`] after each start it answers.
//!
//! The sensor answers no start inside its 2 s power-on warm-up (AM2302 product manual v1.1
//! section 7.4, step 1; AM2302 Technical Manual V1.0, p. 4 section 5.1 item 3 and p. 6 section
//! 5.4 step 1) or within 2 s of the last start it answered (v1.1 section 7.1, note 3; V1.0 p. 5
//! note under figure 8). Such a start breaks rule `interval`, and the line stays released.
//!
//! The sensor runs once `VCC` over `GND` reaches [`START_SUPPLY_V`] (3.0 V, an estimate for a
//! typical sensor under the manuals' 3.3 V) and powers down below [`RELEASE_SUPPLY_V`] (2.7 V,
//! 10% hysteresis). While unpowered it ignores `DATA` and loses its measurement state; when power
//! returns it enters a fresh 2 s warm-up before answering. It draws [`MEASURING_CURRENT_A`]
//! (500 uA typical) during warm-up and for [`MEASURING_PS`] from each start it answers, and
//! [`SLEEP_CURRENT_A`] (15 uA typical) otherwise (AM2302 product manual v1.1, table 4). While its
//! supply gate is off it draws what it draws on powering up, faded below [`MIN_SUPPLY_V`], so a
//! supply too weak to hold it up settles below the gate instead of switching it on and off.
//!
//! The DHT11 answers the same way with the numbers of [`DHT11`], from Aosong's DHT11 product
//! manual, version 1.3 (2017-03-31). Its bytes are the humidity in whole %RH and 0, then the
//! temperature's whole degrees and its tenths, whose top bit is the sign, and the checksum.

use std::sync::Arc;

use orbe_model::{
    Cx, Device, Draw, Drives, Error, Idle, Levels, Params, PulseTarget, Pulses, Quantity, State,
    Stop, Time,
};

const US: u64 = 1_000_000;
const S: u64 = 1_000_000 * US;

/// Watch order: `DATA` against `input_threshold` fractions of supply, then the supply watch: high
/// once `V(VCC) - V(GND)` rises to [`START_SUPPLY_V`], low once it falls below
/// [`RELEASE_SUPPLY_V`].
pub const WATCH_DATA: usize = 0;
pub const WATCH_SUPPLY: usize = 1;

/// Minimum operating supply `VDD = 3.3 V` (Aosong AM2302 Technical Manual V1.0, p. 2 Table 2,
/// "Electric Specification", and p. 4 §3.1; AM2302 product manual v1.1, Table 4). The draw holds
/// from here up.
pub const MIN_SUPPLY_V: f64 = 3.3;
/// Volt. Where the simulated sensor, a typical one, starts, under the [`MIN_SUPPLY_V`] the sheets
/// guarantee. Neither gives a typical start, so this is an estimate: the low end of the "3 to 5V
/// power" Adafruit sells the sensor for (product 385). A supply between the two gives
/// `rating.supply_low`.
pub const START_SUPPLY_V: f64 = 3.0;
/// Supply-gate release threshold, 10% below [`START_SUPPLY_V`] (matching `ds18b20`, `ws2812`,
/// `hc_sr04` and `hc_sr501`; neither AM2302 manual specifies a separate brown-out release
/// voltage, so this band is a guess).
pub const RELEASE_SUPPLY_V: f64 = 2.7;

/// Typical dormant supply current `15 uA` (Aosong AM2302 product manual v1.1, table 4, power
/// consumption, dormancy). The older AM2302 Technical Manual V1.0, p. 2 table 2, gives the same.
pub const SLEEP_CURRENT_A: f64 = 15e-6;
/// Typical measuring supply current `500 uA` (Aosong AM2302 product manual v1.1, table 4, power
/// consumption, measuring). The older AM2302 Technical Manual V1.0, p. 2 table 2, gives 1.2 mA.
/// Neither sheet gives a warm-up current, so the warm-up's is assumed to be this.
pub const MEASURING_CURRENT_A: f64 = 500e-6;
/// Typical average supply current `300 uA` when read every 2 s (Aosong AM2302 product manual
/// v1.1, table 4, power consumption, average). The V1.0 table 2 gives 600 uA.
const AVERAGE_CURRENT_UA: u64 = 300;
/// [`MEASURING_CURRENT_A`] and [`SLEEP_CURRENT_A`] in uA, for the whole-number arithmetic below.
const MEASURING_CURRENT_UA: u64 = 500;
const SLEEP_CURRENT_UA: u64 = 15;
/// How long the sensor draws [`MEASURING_CURRENT_A`] from each start it answers, covering its
/// reply and the measurement after it. Neither sheet gives it, so it comes from table 4's
/// average: over one [`INTERVAL_PS`] of `T = 2 s`, measuring for `t` at 500 uA and dormant for
/// `T - t` at 15 uA averages 300 uA when `500 t + 15 (T - t) = 300 T`, so
/// `t = T (300 - 15) / (500 - 15) = 2 s x 285 / 485 = 1.1753 s`.
pub const MEASURING_PS: u64 = INTERVAL_PS * (AVERAGE_CURRENT_UA - SLEEP_CURRENT_UA)
    / (MEASURING_CURRENT_UA - SLEEP_CURRENT_UA);

/// `Tbe` minimum: the shortest host low the sensor takes for a start.
pub const START_MIN_PS: u64 = 800 * US;
/// `Tgo`: from the line's rise after a start to the sensor's first low.
pub const GO_PS: u64 = 30 * US;
/// `Trel` and `Treh`: the response's low and high.
pub const RESPONSE_LOW_PS: u64 = 80 * US;
pub const RESPONSE_HIGH_PS: u64 = 80 * US;
/// `TLOW`: the low that opens each bit.
pub const BIT_LOW_PS: u64 = 50 * US;
/// `TH0` and `TH1`: the high of a 0 and of a 1.
pub const ZERO_HIGH_PS: u64 = 26 * US;
pub const ONE_HIGH_PS: u64 = 70 * US;
/// `Ten`: the last low, before the sensor releases the line.
pub const END_LOW_PS: u64 = 50 * US;
/// Section 7.4, step 1 (v1.1) and p. 6 §5.4 step 1 (V1.0): after power-on the sensor waits 2 s to
/// pass its unstable state and answers nothing during that time.
pub const WARM_UP_PS: u64 = 2 * S;
/// Section 7.1, note 3 (v1.1) and p. 5 note under Fig. 8 (V1.0): reads at least 2 s apart.
pub const INTERVAL_PS: u64 = 2 * S;

/// The range the sensor reports, in tenths: 0 to 100 %RH, and -40 to 80 C, the DHT22 sheet's
/// operating range (section 3). A world value outside it reads as its nearer end.
const HUMIDITY_TENTHS: (f64, f64) = (0.0, 1000.0);
const TEMPERATURE_TENTHS: (f64, f64) = (-400.0, 800.0);

/// What one sensor of the family does in its own way: the times of a read, its currents, and
/// what it reports.
#[derive(Debug, PartialEq)]
pub struct Sheet {
    pub start_min_ps: u64,
    pub go_ps: u64,
    pub response_low_ps: u64,
    pub response_high_ps: u64,
    pub bit_low_ps: u64,
    pub zero_high_ps: u64,
    pub one_high_ps: u64,
    pub end_low_ps: u64,
    pub warm_up_ps: u64,
    pub interval_ps: u64,
    pub measuring_a: f64,
    pub sleep_a: f64,
    pub measuring_ps: u64,
    humidity_tenths: (f64, f64),
    temperature_tenths: (f64, f64),
    /// Whether the bytes are whole units and tenths, a DHT11's, or 16-bit tenths.
    whole_units: bool,
}

pub static DHT22: Sheet = Sheet {
    start_min_ps: START_MIN_PS,
    go_ps: GO_PS,
    response_low_ps: RESPONSE_LOW_PS,
    response_high_ps: RESPONSE_HIGH_PS,
    bit_low_ps: BIT_LOW_PS,
    zero_high_ps: ZERO_HIGH_PS,
    one_high_ps: ONE_HIGH_PS,
    end_low_ps: END_LOW_PS,
    warm_up_ps: WARM_UP_PS,
    interval_ps: INTERVAL_PS,
    measuring_a: MEASURING_CURRENT_A,
    sleep_a: SLEEP_CURRENT_A,
    measuring_ps: MEASURING_PS,
    humidity_tenths: HUMIDITY_TENTHS,
    temperature_tenths: TEMPERATURE_TENTHS,
    whole_units: false,
};

/// Aosong's DHT11 product manual v1.3. The times are table 10's typicals and the ranges tables 1
/// and 2 and the 60 C of the change record.
pub static DHT11: Sheet = Sheet {
    // Table 10's `Tbe` minimum. The text asks for 18 ms, which a sketch should send.
    start_min_ps: 10_000 * US,
    go_ps: 13 * US,
    response_low_ps: 83 * US,
    response_high_ps: 87 * US,
    bit_low_ps: 54 * US,
    zero_high_ps: 24 * US,
    one_high_ps: 71 * US,
    end_low_ps: 54 * US,
    // "Peripheral reading step", step one: no command in the first 1 s after power-on.
    warm_up_ps: S,
    // Section 5.3, sampling period over 2 s.
    interval_ps: 2 * S,
    // Section 5.3: 1.0 mA measuring, 0.06 mA standby.
    measuring_a: 1e-3,
    sleep_a: 60e-6,
    // The v1.3 manual gives no average. D-Robotics' DHT11 sheet (2010-07-30, section 6) has
    // at least 0.5 mA measuring, 0.1 mA standby and 0.2 mA average at one read a second, so a
    // quarter of that second.
    measuring_ps: S / 4,
    humidity_tenths: (50.0, 950.0),
    temperature_tenths: (-200.0, 600.0),
    whole_units: true,
};

/// One measurement, in tenths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Measured {
    pub humidity: u16,
    pub temperature: i16,
}

impl Measured {
    /// What the sensor reads of the world in `cx`, rounded to its resolution: 0.1, or a DHT11's
    /// 1 %RH.
    fn of(cx: &Cx, sheet: &Sheet) -> Measured {
        let tenths = |quantity, step: f64, (min, max): (f64, f64)| {
            ((cx.world(quantity) * 10.0 / step).round() * step).clamp(min, max)
        };
        let step = if sheet.whole_units { 10.0 } else { 1.0 };
        Measured {
            humidity: tenths(Quantity::Humidity, step, sheet.humidity_tenths) as u16,
            temperature: tenths(Quantity::Temperature, 1.0, sheet.temperature_tenths) as i16,
        }
    }

    /// The five bytes a reply sends: humidity, temperature in sign and magnitude, and the
    /// checksum.
    pub fn frame(self, sheet: &Sheet) -> [u8; 5] {
        if sheet.whole_units {
            let magnitude = self.temperature.unsigned_abs();
            let sign = if self.temperature < 0 { 0x80 } else { 0 };
            let (h, t) = ((self.humidity / 10) as u8, (magnitude / 10) as u8);
            let tenths = sign | (magnitude % 10) as u8;
            return [h, 0, t, tenths, h.wrapping_add(t).wrapping_add(tenths)];
        }
        let temperature = if self.temperature < 0 {
            0x8000 | self.temperature.unsigned_abs()
        } else {
            self.temperature.unsigned_abs()
        };
        let [h1, h0] = self.humidity.to_be_bytes();
        let [t1, t0] = temperature.to_be_bytes();
        let sum = [h1, h0, t1, t0]
            .iter()
            .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
        [h1, h0, t1, t0, sum]
    }

    /// The reply's levels from its first low: a low pulls the line, a high releases it.
    fn reply(self, sheet: &Sheet) -> Vec<(bool, u64)> {
        let mut levels = vec![
            (false, sheet.response_low_ps),
            (true, sheet.response_high_ps),
        ];
        for byte in self.frame(sheet) {
            for bit in (0..8).rev() {
                let high = if byte >> bit & 1 == 1 {
                    sheet.one_high_ps
                } else {
                    sheet.zero_high_ps
                };
                levels.extend([(false, sheet.bit_low_ps), (true, high)]);
            }
        }
        levels.push((false, sheet.end_low_ps));
        levels
    }
}

/// The sensor: its supply state, what it measured last, when it measures next, and when it next
/// answers a start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dht22 {
    sheet: &'static Sheet,
    /// Whether the host supply gate is on (`VCC - GND >= START_SUPPLY_V` until below
    /// `RELEASE_SUPPLY_V`).
    gated: bool,
    /// When the supply watch last rose above `START_SUPPLY_V`, `None` while unpowered.
    powered_since: Option<Time>,
    held: Option<Measured>,
    measure_at: Option<Time>,
    /// When the measuring current after the last start it answered ends.
    measuring_until: Option<Time>,
    ready_at: Option<Time>,
}

impl State for Dht22 {}

impl Dht22 {
    fn reset_state(&mut self) {
        self.powered_since = None;
        self.held = None;
        self.measure_at = None;
        self.measuring_until = None;
        self.ready_at = None;
    }
}

impl Device for Dht22 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature, Quantity::Humidity];
    const MIN_SUPPLY_V: Option<f64> = Some(START_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    /// `dht11` is true for a DHT11 and absent or false for a DHT22.
    fn new(params: &Params<'_>) -> Result<Dht22, Error> {
        Ok(Dht22 {
            sheet: if params.bool("dht11") == Some(true) {
                &DHT11
            } else {
                &DHT22
            },
            gated: false,
            powered_since: None,
            held: None,
            measure_at: None,
            measuring_until: None,
            ready_at: None,
        })
    }

    /// Measures when the run reaches `measure_at`, the end of warm-up or of a reply, and stops
    /// there and at `measuring_until` so the supply draw drops from measuring to dormant at that
    /// instant. Its drives never change: the host plays the reply.
    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        if !self.gated {
            return None;
        }
        let next = match (self.measure_at, self.measuring_until) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let at = next.filter(|&at| at <= limit)?;
        if self.measure_at == Some(at) {
            self.held = Some(Measured::of(cx, self.sheet));
            self.measure_at = None;
        }
        if self.measuring_until == Some(at) {
            self.measuring_until = None;
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    fn draw(&self) -> Draw {
        if !self.gated {
            return Draw::NONE;
        }
        let amps = if self.held.is_none() || self.measuring_until.is_some() {
            self.sheet.measuring_a
        } else {
            self.sheet.sleep_a
        };
        Draw {
            amps,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    /// What it draws on powering up, faded below [`MIN_SUPPLY_V`]. Neither sheet gives a draw below
    /// 3.3 V. Drawing nothing here would let a supply too weak for the warm-up current rise back
    /// over the gate once released and fall under it once powered, with no point to settle at.
    /// Drawing what power-up draws makes the load the same on both sides of the gate, as a
    /// `ws2812`'s idle current does.
    fn released_draw(&self) -> Draw {
        Draw {
            amps: self.sheet.measuring_a,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    fn supply_released(&mut self) {
        self.gated = false;
        self.reset_state();
    }

    fn supply_powered(&mut self, _levels: Levels) {
        self.gated = true;
    }

    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        if !levels.high(WATCH_SUPPLY) {
            self.gated = false;
            self.reset_state();
            return;
        }
        if self.powered_since.is_none() {
            self.powered_since = Some(at);
            let ready = Time::from_ps(at.as_ps().saturating_add(self.sheet.warm_up_ps));
            self.held = None;
            self.measure_at = Some(ready);
            self.ready_at = Some(ready);
        }
    }
}

impl PulseTarget for Dht22 {
    /// The line rests high on its pull-up. The sensor reads no idle.
    const IDLE: Idle = Idle {
        level: true,
        after: u64::MAX,
    };
    const OPEN_DRAIN: bool = true;

    /// A low of at least the sheet's `start_min_ps` that ends at `at` is a start. The sensor's own lows
    /// are shorter, so it never takes its reply for one.
    fn pulse(&mut self, cx: &mut Cx, at: Time, level: bool, width: u64) {
        if !self.gated {
            return;
        }
        if level || width < self.sheet.start_min_ps {
            return;
        }
        let Some(ready_at) = self.ready_at else {
            return;
        };
        if at < ready_at {
            cx.broke("interval", at);
            return;
        }
        let held = self
            .held
            .expect("the sensor measures by the end of its warm-up");
        let reply = held.reply(self.sheet);
        let start = at.as_ps() + self.sheet.go_ps;
        let end = start + reply.iter().map(|&(_, ps)| ps).sum::<u64>();
        cx.pulses(
            Time::from_ps(start),
            Pulses {
                idle: true,
                pulses: Arc::from(reply),
            },
        );
        self.ready_at = Some(Time::from_ps(at.as_ps() + self.sheet.interval_ps));
        self.measure_at = Some(Time::from_ps(end));
        self.measuring_until = Some(Time::from_ps(at.as_ps() + self.sheet.measuring_ps));
    }
}
