//! The 74AHCT125 as a device: four buffers, each with its own active-low output enable.
//! TI SNx4AHCT125, SCLS264R.
//!
//! While `OEn` is low, `Yn` drives the level of `An`. While `OEn` is high, `Yn` is off
//! (section 7.4, the function table). The inputs read TTL levels, fixed volts over `GND`, which
//! the host's watches carry.
//!
//! A change of `An` reaches `Yn` after the part's `delay_ps`, `OEn` falling turns `Yn` on after
//! `enable_ps`, and `OEn` rising turns it off after `disable_ps`. The part file gives each, from
//! section 5.5. A gate holds one pending change, so a pulse on `An` shorter than the delay never
//! reaches `Yn`, and a newer change replaces an older one still pending.
//!
//! Once the supply rises to [`MIN_VCC_V`] the host drives the outputs. At that moment each `Yn`
//! takes the level its `OEn` and `An` hold, with no delay. Once the supply falls below
//! [`RELEASE_VCC_V`] the host releases every output and the device ignores its inputs. A buffer
//! keeps no state but its outputs, so nothing else is lost.

use orbe_model::{Cx, Device, Drive, Drives, Error, Levels, Params, State, Stop, Time};

/// The four buffers.
pub const GATES: usize = 4;
/// `Y1` to `Y4`.
pub const OUTPUTS: usize = GATES;
/// Watch order: `A1` to `A4`, then `OE1` to `OE4`, then the supply.
pub const WATCH_A: [usize; GATES] = [0, 1, 2, 3];
pub const WATCH_OE: [usize; GATES] = [4, 5, 6, 7];
pub const WATCH_SUPPLY: usize = 8;
/// The logic watches, the supply aside.
const LOGIC: usize = 8;

/// The supply the part starts to drive from. SCLS264R characterizes the part from 4.5 V only
/// (section 5.2), and the part keeps driving below that while `rating.supply_low` warns. The
/// threshold is an estimate: the same family with CMOS inputs, the SN74AHC125, runs from 2 V.
pub const MIN_VCC_V: f64 = 2.0;
/// The part stops driving once its supply falls below this. The sheet gives no power-on reset
/// or falling threshold, so the 0.2 V band is an estimate.
pub const RELEASE_VCC_V: f64 = 1.8;

/// The three delays, picoseconds, from the part's params.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Delays {
    /// `An` to `Yn`, tPLH and tPHL.
    data: u64,
    /// `OEn` low to `Yn` on, tPZH and tPZL.
    enable: u64,
    /// `OEn` high to `Yn` off, tPHZ and tPLZ.
    disable: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ahct125 {
    delays: Delays,
    /// What each `Yn` drives now.
    out: [Drive; GATES],
    /// A change each `Yn` takes at its time.
    due: [Option<(Time, Drive)>; GATES],
    /// The logic levels at the last input, or `None` while the part is powered down.
    prev: Option<[bool; LOGIC]>,
    /// Releases the outputs 1 ps after an `input` saw the supply fall, for a caller with no
    /// supply gate.
    reset_due: Option<Time>,
}

impl State for Ahct125 {}

impl Ahct125 {
    /// Powered down, or powered up now from `levels`, each output at once at the level its pins
    /// ask for.
    fn power_on(delays: Delays, levels: Option<Levels>) -> Ahct125 {
        let prev = levels.map(logic);
        Ahct125 {
            delays,
            out: prev.map_or([Drive::Off; GATES], |pins| {
                std::array::from_fn(|gate| wanted(&pins, gate))
            }),
            due: [None; GATES],
            prev,
            reset_due: None,
        }
    }

    fn next(&self) -> Option<Time> {
        self.due
            .iter()
            .flatten()
            .map(|&(at, _)| at)
            .chain(self.reset_due)
            .min()
    }
}

fn logic(levels: Levels) -> [bool; LOGIC] {
    std::array::from_fn(|watch| levels.high(watch))
}

/// The drive the pins ask `gate` for: off while its enable is high, else the level of its input.
fn wanted(pins: &[bool; LOGIC], gate: usize) -> Drive {
    if pins[WATCH_OE[gate]] {
        Drive::Off
    } else if pins[WATCH_A[gate]] {
        Drive::High
    } else {
        Drive::Low
    }
}

fn later(at: Time, delay: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(delay))
}

impl Device for Ahct125 {
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_VCC_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_VCC_V);

    fn new(params: &Params<'_>) -> Result<Ahct125, Error> {
        let delay = |field| match params.int(field) {
            Some(ps @ 1..) => Ok(ps as u64),
            _ => Err(Error("each delay is 1 ps or more")),
        };
        let delays = Delays {
            data: delay("delay_ps")?,
            enable: delay("enable_ps")?,
            disable: delay("disable_ps")?,
        };
        Ok(Ahct125::power_on(delays, None))
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let at = self.next().filter(|&at| at <= limit)?;
        if self.reset_due == Some(at) {
            *self = Ahct125::power_on(self.delays, None);
        }
        for gate in 0..GATES {
            if let Some((time, drive)) = self.due[gate]
                && time == at
            {
                self.out[gate] = drive;
                self.due[gate] = None;
            }
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::new(self.out)
    }

    fn supply_released(&mut self) {
        *self = Ahct125::power_on(self.delays, None);
    }

    fn supply_powered(&mut self, levels: Levels) {
        *self = Ahct125::power_on(self.delays, Some(levels));
    }

    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        if !levels.high(WATCH_SUPPLY) {
            // A supply gate calls `supply_released` at once. A caller without one lands here,
            // and the outputs go off 1 ps later, since `input` leaves the drives alone.
            self.prev = None;
            self.due = [None; GATES];
            if self.out.iter().any(|&drive| drive != Drive::Off) {
                self.reset_due = Some(later(at, 1));
            }
            return;
        }
        let now = logic(levels);
        let Some(prev) = self.prev.replace(now) else {
            // Only a caller without a supply gate reaches this. Each output takes its level 1 ps
            // later.
            for gate in 0..GATES {
                let drive = wanted(&now, gate);
                self.due[gate] = (drive != self.out[gate]).then(|| (later(at, 1), drive));
            }
            return;
        };
        for gate in 0..GATES {
            let drive = wanted(&now, gate);
            let delay = if prev[WATCH_OE[gate]] != now[WATCH_OE[gate]] {
                if drive == Drive::Off {
                    self.delays.disable
                } else {
                    self.delays.enable
                }
            } else if prev[WATCH_A[gate]] != now[WATCH_A[gate]] {
                self.delays.data
            } else {
                continue;
            };
            if drive == self.out[gate] {
                // Back to the level it drives before the change reached it: the pulse is
                // shorter than the delay and never reaches the output.
                self.due[gate] = None;
            } else if self.due[gate].is_none_or(|(_, pending)| pending != drive) {
                self.due[gate] = Some((later(at, delay), drive));
            }
        }
    }
}
