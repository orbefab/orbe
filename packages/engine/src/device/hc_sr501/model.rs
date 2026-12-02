//! The HC-SR501 passive infrared motion sensor module, as a device: a BISS0001 PIR controller
//! behind a 3.3 V regulator, with one push-pull output.
//!
//! The numbers come from two sheets.
//!
//! - "HC-SR501 PIR Motion Detector", the module's three-page product description. Page 1 lists
//!   the trigger modes, the 2.5 s default block time, the 4.5 V to 20 V supply, the quiescent
//!   current and the one-minute warm-up. Page 2 is the board's schematic. Page 3 repeats them as a
//!   table.
//! - "BISS0001 Micro Power PIR Motion Detector IC", the controller's sheet. It gives
//!   `Tx ~ 24576 x R10 x C6`, the time the output stays high after a trigger, and
//!   `Ti ~ 24 x R9 x C7`, the time after the output falls during which triggers are inhibited.
//!
//! The sensor's view of the room is the live input `motion`, true while it sees a body move. The
//! output, `OUT`, follows the BISS0001's two modes, which the module's jumper picks (page 1,
//! "Triggered in two ways").
//!
//! - Retriggerable, `H`, the default: `OUT` goes high when motion starts, stays high while it
//!   lasts, and falls `delay` after the motion ends. Each new motion inside `delay` restarts it.
//! - Single trigger, `L`: `OUT` goes high when motion starts and falls `delay` later, whatever the
//!   motion does meanwhile.
//!
//! After `OUT` falls, the module ignores motion for the block time, 2.5 s (page 1, "induction
//! blocking time"). Motion that still holds when the block ends triggers again then.
//!
//! After power-up the module takes `warmup`, a minute by default (page 1, "Instructions for use"),
//! to settle, and `OUT` stays low and ignores motion until then. The real module may pulse `OUT`
//! zero to three times in that minute. This one does not. Motion that already holds when the
//! warm-up ends triggers then.
//!
//! The module runs once its supply reaches 4.5 V, the sheet's minimum, and stops below
//! [`RELEASE_SUPPLY_V`]. Stopped, it forgets its timers and warms up again on the next power-up.

use orbe_model::{Cx, Device, Draw, Drive, Drives, Error, Levels, Params, State, Stop, Time};

/// The supply watch: high once `VCC` over `GND` reaches [`MIN_SUPPLY_V`], low once it falls
/// below [`RELEASE_SUPPLY_V`], the band the host keeps the output on.
pub const WATCH_SUPPLY: usize = 0;

/// Index of the live input `motion` in [`Device::INPUTS`].
pub const MOTION: usize = 0;

const S: u64 = 1_000_000_000_000;
const MS: u64 = 1_000_000_000;

/// Page 1, "Wide operating voltage range: default voltage DC4.5V-20V". The module runs from here.
pub const MIN_SUPPLY_V: f64 = 4.5;
/// The module stops below this. The sheet gives no release voltage, so the band is 10 % of
/// [`MIN_SUPPLY_V`], as on `ds18b20` and `ws2812`. A guess.
pub const RELEASE_SUPPLY_V: f64 = 4.05;

/// Page 1, "static current <50 microamps", and page 3, "Quiescent Current <50uA". The sheet's
/// maximum stands in for the draw, since it gives no typical.
pub const QUIESCENT_A: f64 = 50e-6;

/// Page 1, "With induction blocking time (the default setting: 2.5s blocked time)", and page 3,
/// "Block time 2.5S(default)". Typical. The schematic on page 2 agrees: R33 is 1 Mohm and CY2 is
/// 100 nF on the BISS0001's `Ti` pins, and 24 x 1 Mohm x 100 nF is 2.4 s.
pub const BLOCK_PS: u64 = 2_500 * MS;

/// Page 1, "Sensor module is powered up after a minute". The default `warmup` param. Typical.
pub const WARMUP_PS: u64 = 60 * S;

/// The longest `warmup` a part may set: the sheet's minute. A shorter one starts the sensor
/// sooner than the real module, for a test or a demo.
pub const WARMUP_MAX_PS: u64 = WARMUP_PS;

/// Page 1, "Adjust the delay potentiometer clockwise ... (300S) ... shorten the induction delay
/// (5S)", and page 3, "Delay time 5-300S". The delay pot's two ends.
pub const DELAY_MIN_PS: u64 = 5 * S;
pub const DELAY_MAX_PS: u64 = 300 * S;

/// Where the module is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Unpowered, or powered with its power-up time not yet seen.
    Off,
    /// Warming up, `OUT` low, until the time.
    Warming(Time),
    /// Armed, `OUT` low.
    Idle,
    /// `OUT` high. It falls at the time, or, retriggerable with motion holding, `None` until the
    /// motion ends.
    High(Option<Time>),
    /// `OUT` low, motion ignored, until the time.
    Blocked(Time),
}

/// The module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HcSr501 {
    warmup: u64,
    delay: u64,
    retrigger: bool,
    phase: Phase,
    /// Since when the supply watch has read high, `None` while it reads low.
    powered_since: Option<Time>,
    /// Whether the supply gate is on.
    gated: bool,
    /// The motion the module last acted on.
    motion: bool,
    /// The last time `run_until` reached.
    reached: Time,
}

impl State for HcSr501 {}

impl HcSr501 {
    fn later(at: Time, ps: u64) -> Time {
        Time::from_ps(at.as_ps().saturating_add(ps))
    }

    /// `OUT` goes high at `at`: until `delay` later, or, retriggerable with motion holding,
    /// until the motion ends.
    fn trigger(&mut self, at: Time) {
        self.phase = if self.retrigger {
            Phase::High(None)
        } else {
            Phase::High(Some(Self::later(at, self.delay)))
        };
    }

    /// The next time a timer runs out after `reached`.
    fn timer(&self) -> Option<Time> {
        match self.phase {
            Phase::Warming(at) | Phase::Blocked(at) | Phase::High(Some(at)) => Some(at),
            Phase::Off | Phase::Idle | Phase::High(None) => None,
        }
    }

    /// Runs the timer that runs out at `at`, with `motion` the motion then.
    fn expire(&mut self, at: Time, motion: bool) {
        match self.phase {
            Phase::Warming(_) | Phase::Blocked(_) => {
                self.phase = Phase::Idle;
                if motion {
                    self.trigger(at);
                }
            }
            Phase::High(Some(_)) => self.phase = Phase::Blocked(Self::later(at, BLOCK_PS)),
            Phase::Off | Phase::Idle | Phase::High(None) => {}
        }
    }

    /// The motion changes to `motion` at `at`.
    fn sees(&mut self, at: Time, motion: bool) {
        self.motion = motion;
        match self.phase {
            Phase::Idle if motion => self.trigger(at),
            Phase::High(None) if !motion => {
                self.phase = Phase::High(Some(Self::later(at, self.delay)));
            }
            Phase::High(Some(_)) if motion && self.retrigger => self.phase = Phase::High(None),
            _ => {}
        }
    }
}

impl Device for HcSr501 {
    const INPUTS: &'static [&'static str] = &["motion"];
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    /// `warmup_ps` and `delay_ps` in picoseconds, and `retrigger`. Each has its default when
    /// absent: [`WARMUP_PS`], [`DELAY_MIN_PS`] and retriggerable, the jumper's factory setting
    /// (page 3, "Default repeated trigger").
    fn new(params: &Params<'_>) -> Result<HcSr501, Error> {
        let warmup = match params.int("warmup_ps") {
            None => WARMUP_PS,
            Some(ps) => u64::try_from(ps).map_err(|_| Error("hc_sr501 warmup is negative"))?,
        };
        let delay = match params.int("delay_ps") {
            None => DELAY_MIN_PS,
            Some(ps) => match u64::try_from(ps) {
                Ok(ps) if ps > 0 => ps,
                _ => return Err(Error("hc_sr501 delay must be positive")),
            },
        };
        Ok(HcSr501 {
            warmup,
            delay,
            retrigger: params.bool("retrigger").unwrap_or(true),
            phase: Phase::Off,
            powered_since: None,
            gated: false,
            motion: false,
            reached: Time::ZERO,
        })
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let motion = cx.input(MOTION) != 0.0;
        let stop = |at| {
            Some(Stop {
                at,
                sample: false,
                record: false,
            })
        };
        // The supply watch fell, or rose at a time `input` gave: the phase follows 1 ps later.
        let next = Self::later(self.reached, 1);
        let start = match (self.gated, self.powered_since) {
            (true, Some(since)) => Some(since),
            _ => None,
        };
        match (self.phase, start) {
            (Phase::Off, Some(since)) if next <= limit => {
                // Nothing drives differently yet: warming holds `OUT` low as off does.
                self.phase = Phase::Warming(Self::later(since, self.warmup));
            }
            (Phase::Off, _) => {}
            (_, None) if next <= limit => {
                self.phase = Phase::Off;
                self.reached = next;
                return stop(next);
            }
            _ => {}
        }
        if motion != self.motion && next <= limit {
            if self.phase == Phase::Off {
                self.motion = motion;
            } else {
                // The motion changed at `reached`, where the host landed this device. The module
                // acts on it 1 ps later.
                self.sees(next, motion);
                if self.timer().is_some_and(|at| at <= next) {
                    self.expire(next, motion);
                }
                self.reached = next;
                return stop(next);
            }
        }
        match self.timer() {
            Some(at) if at <= limit => {
                let at = at.max(next);
                self.expire(at, motion);
                self.reached = at;
                stop(at)
            }
            _ => {
                self.reached = limit;
                None
            }
        }
    }

    fn drive(&self) -> Drives {
        let out = if matches!(self.phase, Phase::High(_)) {
            Drive::High
        } else {
            Drive::Low
        };
        Drives::new([out])
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: QUIESCENT_A,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    fn supply_released(&mut self) {
        self.gated = false;
        self.phase = Phase::Off;
    }

    fn supply_powered(&mut self, _levels: Levels) {
        self.gated = true;
        self.phase = Phase::Off;
    }

    /// Notes when the supply watch rose, the time the warm-up counts from. `run_until` acts on it.
    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        match (self.powered_since, levels.high(WATCH_SUPPLY)) {
            (None, true) => self.powered_since = Some(at),
            (Some(_), false) => self.powered_since = None,
            _ => {}
        }
    }
}
