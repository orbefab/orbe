//! The HX711, a 24-bit converter for load cells, as a device. The numbers come from its maker's
//! sheet, Avia Semiconductor, "24-Bit Analog-to-Digital Converter (ADC) for Weigh Scales", V2.0.
//! A page below is one of it.
//!
//! The chip converts the volts between two of its pins against its own analog supply, `AVDD`, 10
//! or 80 times a second. `DOUT` goes low when a reading is ready. Each pulse on `PD_SCK` then
//! shifts out one of its 24 bits, and the 25th takes `DOUT` high again. Pulses 25, 26 and 27 also
//! choose the channel and the gain of the next conversion (page 4). A reading that comes after a
//! start or another choice takes the settling time instead.
//!
//! `PD_SCK` high for more than 60 us turns the chip off, with the supply it makes for the cell
//! (page 5). On the next low it starts again, with the channel and the gain it had. An older issue
//! of the sheet says channel A at 128 there, which is the same for most sketches. The pulse that
//! turns the chip off is not one of a read, so it makes no choice.
//!
//! The sheet leaves some things open, and here the model is a guess.
//!
//! - A reading is the volts at the instant its conversion ends. The sheet names no filter.
//! - A reading nobody takes gives way to the next with `DOUT` still low.
//! - A read under way when a conversion ends keeps its bits, and that conversion is lost. After a
//!   whole conversion time the read counts as given up.
//! - `DOUT` is high while the chip is off.
//! - Powering down right after a gain or channel change keeps the new choice; page 5 says the
//!   change may be lost unless the chip settles first.

use orbe_model::{Cx, Device, Draw, Drive, Drives, Error, Levels, Params, State, Stop, Time};

pub const WATCH_SCK: usize = 0;
/// High once `DVDD` reaches [`MIN_SUPPLY_V`], low once it falls below [`RELEASE_SUPPLY_V`].
pub const WATCH_SUPPLY: usize = 1;

/// The samples: each input pin and `AVDD`, over `AGND`.
pub const INPA: usize = 0;
pub const INNA: usize = 1;
pub const INPB: usize = 2;
pub const INNB: usize = 3;
pub const AVDD: usize = 4;

/// Page 3, Table 2, "Power supply voltage", `DVDD`, `AVDD` and `VSUP` from 2.6 V.
pub const MIN_SUPPLY_V: f64 = 2.6;
/// The sheet gives no level where the chip stops, so the band is 10 %, as on `ds18b20`. A guess.
pub const RELEASE_SUPPLY_V: f64 = 2.34;

/// Table 2, typical: the analog supply's 1400 uA, regulator included, and the digital 100 uA.
pub const RUNNING_A: f64 = 1.5e-3;
/// Table 2, typical, off: 0.3 uA and 0.2 uA.
pub const OFF_A: f64 = 0.5e-6;

const NS: u64 = 1_000;
const US: u64 = 1_000 * NS;
const MS: u64 = 1_000 * US;

/// Page 5, `T2`, `PD_SCK` rising to `DOUT` ready. The sheet's maximum.
pub const DOUT_PS: u64 = 100 * NS;
/// Page 5, Fig. 3.
pub const POWER_DOWN_PS: u64 = 60 * US;

/// Table 2, "Common mode input": from 1.2 V over `AGND` to 1.3 V under `AVDD`.
const COMMON_LOW_V: f64 = 1.2;
const COMMON_HIGH_V: f64 = 1.3;

const BITS: u8 = 24;

/// What the pulses of a read choose for the next conversion (Table 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    A128,
    B32,
    A64,
}

impl Choice {
    /// The choice after `pulses`. More than 27 change nothing more.
    fn after(pulses: u8) -> Option<Choice> {
        match pulses {
            0..=BITS => None,
            25 => Some(Choice::A128),
            26 => Some(Choice::B32),
            _ => Some(Choice::A64),
        }
    }
}

/// The reading for `volts` between the inputs at `gain`, against `supply`. Full scale is half of
/// `supply / gain` either way, and past it the reading stays at its end (page 4).
fn convert(volts: f64, gain: f64, supply: f64) -> i32 {
    const FULL: f64 = 8_388_608.0;
    if supply <= 0.0 {
        return 0;
    }
    (volts * gain * 2.0 / supply * FULL)
        .round()
        .clamp(-FULL, FULL - 1.0) as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hx711 {
    /// Picoseconds between readings, and from a start or a new choice to the first one.
    period: u64,
    settling: u64,
    /// The supply gate is on.
    gated: bool,
    /// Since when the supply watch has read high.
    supplied: Option<Time>,
    /// `PD_SCK` stayed high, so the chip is off until it goes low.
    off: bool,
    sck: bool,
    rose: Time,
    /// When the chip comes back on.
    wakes: Option<Time>,
    /// When the conversion under way ends. `None` until the chip starts.
    ends: Option<Time>,
    /// When it would end had no pulse made another choice.
    steady: Time,
    choice: Choice,
    /// Whether the sketch has chosen a channel with 25 to 27 pulses since power-on.
    chosen: bool,
    /// `choice` and `chosen` before the last pulse.
    before: Choice,
    before_chosen: bool,
    /// The choice the last reading was made with.
    converted: Choice,
    /// The reading that `DOUT` shifts out.
    bits: u32,
    /// A reading waits or is being read.
    ready: bool,
    /// Pulses since the reading was ready, and when the first one came.
    pulses: u8,
    began: Time,
    /// Pulses since the last reading that came with none ready.
    early: u8,
    dout: bool,
    /// `DOUT`'s next level, and when it takes it.
    turns: Option<(Time, bool)>,
    reached: Time,
}

impl State for Hx711 {}

fn later(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

impl Hx711 {
    /// The chip as it starts, but for its choice.
    fn restart(&mut self) {
        self.off = false;
        self.wakes = None;
        self.ends = None;
        self.ready = false;
        self.pulses = 0;
        self.early = 0;
        self.dout = true;
        self.turns = None;
    }

    fn start(&mut self, at: Time) {
        self.ends = Some(later(at, self.settling));
        self.steady = later(at, self.settling);
    }

    /// The pulse that rose at `at`.
    fn pulse(&mut self, at: Time) {
        self.before = self.choice;
        self.before_chosen = self.chosen;
        if !self.ready && self.pulses == 0 {
            self.early = self.early.saturating_add(1);
            return;
        }
        if self.pulses == 0 {
            self.began = at;
        }
        self.pulses = self.pulses.saturating_add(1);
        let level = match BITS.checked_sub(self.pulses) {
            Some(bit) => self.bits >> bit & 1 == 1,
            None => true,
        };
        self.turns = Some((later(at, DOUT_PS), level));
        if let Some(choice) = Choice::after(self.pulses) {
            self.ready = false;
            self.choice = choice;
            self.chosen = true;
            self.ends = Some(if choice == self.converted {
                self.steady
            } else {
                later(at, self.settling)
            });
        }
    }

    /// A clock pulse that fell at `at`, without holding high long enough to power down.
    fn pulse_end(&mut self, cx: &mut Cx, at: Time) {
        if self.early == BITS || self.pulses == 28 {
            cx.broke("read_early", at);
        }
    }

    /// The conversion under way ends at `at`. Whether its volts are the next reading.
    fn end(&mut self, cx: &mut Cx, at: Time) -> bool {
        self.steady = later(at, self.period);
        self.ends = Some(self.steady);
        if (1..=BITS).contains(&self.pulses) {
            if at.as_ps() - self.began.as_ps() < self.period {
                return false;
            }
            cx.broke("read_short", at);
        }
        self.pulses = 0;
        self.early = 0;
        self.ready = true;
        self.dout = false;
        self.turns = None;
        true
    }
}

impl Device for Hx711 {
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    /// `fast` is the `RATE` pin high: 80 readings a second and 50 ms to settle, not 10 and 400 ms
    /// (Table 2).
    fn new(params: &Params<'_>) -> Result<Hx711, Error> {
        let fast = params.bool("fast").unwrap_or(false);
        let (period, settling) = if fast {
            (12_500 * US, 50 * MS)
        } else {
            (100 * MS, 400 * MS)
        };
        Ok(Hx711 {
            period,
            settling,
            gated: false,
            supplied: None,
            off: false,
            sck: false,
            rose: Time::ZERO,
            wakes: None,
            ends: None,
            steady: Time::ZERO,
            choice: Choice::A128,
            chosen: false,
            before: Choice::A128,
            before_chosen: false,
            converted: Choice::A128,
            bits: 0,
            ready: false,
            pulses: 0,
            began: Time::ZERO,
            early: 0,
            dout: true,
            turns: None,
            reached: Time::ZERO,
        })
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        if self.gated && !self.off && self.ends.is_none() {
            self.start(self.supplied.unwrap_or(self.reached));
        }
        let turns = self.turns.map(|(at, _)| at);
        let powers_down =
            (self.gated && self.sck && !self.off).then(|| later(self.rose, POWER_DOWN_PS));
        let ends = self.ends.filter(|_| self.gated && !self.off);
        let next = [turns, powers_down, ends, self.wakes]
            .into_iter()
            .flatten()
            .min();
        let Some(at) = next
            .map(|at| at.max(later(self.reached, 1)))
            .filter(|&at| at <= limit)
        else {
            self.reached = limit;
            return None;
        };
        self.reached = at;
        let mut sample = false;
        if self.wakes.is_some_and(|wakes| wakes <= at) {
            self.restart();
            self.start(at);
        } else if powers_down.is_some_and(|down| down <= at) {
            self.restart();
            self.choice = self.before;
            self.chosen = self.before_chosen;
            self.off = true;
        } else {
            if let Some((_, level)) = self.turns.take_if(|&mut (turn, _)| turn <= at) {
                self.dout = level;
            }
            if ends.is_some_and(|end| end <= at) {
                sample = self.end(cx, at);
            }
        }
        Some(Stop {
            at,
            sample,
            record: false,
        })
    }

    /// `DOUT`, then `BASE`, which switches the supply of the cell.
    fn drive(&self) -> Drives {
        let level = |high| if high { Drive::High } else { Drive::Low };
        Drives::new([level(self.dout), level(!self.off)])
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: if self.off { OFF_A } else { RUNNING_A },
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    /// What it draws on powering up, faded below [`MIN_SUPPLY_V`], so a supply too weak for
    /// [`RUNNING_A`] settles below the gate at t = 0 rather than bouncing across it.
    fn released_draw(&self) -> Draw {
        Draw {
            amps: RUNNING_A,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    fn supply_released(&mut self) {
        self.restart();
        self.gated = false;
        self.supplied = None;
        self.choice = Choice::A128;
        self.chosen = false;
        self.before = Choice::A128;
        self.before_chosen = false;
        self.converted = Choice::A128;
    }

    fn supply_powered(&mut self, levels: Levels) {
        self.gated = true;
        self.sck = levels.high(WATCH_SCK);
        self.before = self.choice;
        self.before_chosen = self.chosen;
    }

    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        match (self.supplied, levels.high(WATCH_SUPPLY)) {
            (None, true) => {
                self.supplied = Some(at);
                self.rose = at;
            }
            (Some(_), false) => self.supplied = None,
            _ => {}
        }
        let sck = levels.high(WATCH_SCK);
        if sck == self.sck {
            return;
        }
        self.sck = sck;
        if sck {
            self.rose = at;
            self.wakes = None;
            if self.gated && !self.off {
                self.pulse(at);
            }
        } else if self.off {
            self.wakes = Some(later(at, 1));
        } else if self.gated {
            self.pulse_end(cx, at);
        }
    }

    fn sample(&mut self, cx: &mut Cx, at: Time, volts: &[f64]) {
        let (plus, minus, gain) = match self.choice {
            Choice::A128 => (volts[INPA], volts[INNA], 128.0),
            Choice::A64 => (volts[INPA], volts[INNA], 64.0),
            Choice::B32 => (volts[INPB], volts[INNB], 32.0),
        };
        let supply = volts[AVDD];
        let common = COMMON_LOW_V..=supply - COMMON_HIGH_V;
        if self.chosen && !(common.contains(&plus) && common.contains(&minus)) {
            cx.broke("common_mode", at);
        }
        self.bits = convert(plus - minus, gain, supply).cast_unsigned() & 0xFF_FFFF;
        self.converted = self.choice;
    }

    fn sampling(&self) -> u32 {
        if !self.chosen {
            return 0;
        }
        match self.choice {
            Choice::A128 | Choice::A64 => (1 << INPA) | (1 << INNA),
            Choice::B32 => (1 << INPB) | (1 << INNB),
        }
    }
}
