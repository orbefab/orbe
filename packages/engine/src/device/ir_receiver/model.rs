//! 38 kHz infrared receiver IC (TL1838 datasheet; Vishay TSOP382/384 Rev. 2.1 for pull-up,
//! turn-on delay `260 us` and typical `+50 us` pulse stretch). Active-low open-collector output
//! with internal pull-up; powers up at `2.7 V` (TL1838 Table 5 & 9), releases at `2.43 V` (est.).

use orbe_model::{Cx, Device, Draw, Drive, Drives, Error, Levels, Params, State, Stop, Time};

pub const MIN_SUPPLY_V: f64 = 2.7;
pub const RELEASE_SUPPLY_V: f64 = 2.43;
pub const DEFAULT_DELAY_PS: u64 = 260_000_000;
pub const DEFAULT_STRETCH_PS: u64 = 50_000_000;
pub const DEFAULT_QUIESCENT_NA: i64 = 800_000;

const CAP: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IrReceiver {
    delay_ps: u64,
    stretch_ps: u64,
    quiescent_a: f64,
    powered: bool,
    room_on: bool,
    out_low: bool,
    queue: [(Time, bool); CAP],
    head: u8,
    len: u8,
    reached: Time,
}

impl State for IrReceiver {}

impl IrReceiver {
    fn later(at: Time, ps: u64) -> Time {
        Time::from_ps(at.as_ps().saturating_add(ps))
    }
    fn idx(&self, off: u8) -> usize {
        (usize::from(self.head) + usize::from(off)) % CAP
    }
    fn back(&self) -> Option<(Time, bool)> {
        (self.len > 0).then(|| self.queue[self.idx(self.len - 1)])
    }
    fn last_low(&self) -> bool {
        self.back().map_or(self.out_low, |(_, low)| low)
    }
    fn push(&mut self, at: Time, low: bool) {
        if usize::from(self.len) == CAP {
            self.head = ((usize::from(self.head) + 1) % CAP) as u8;
            self.len -= 1;
        }
        let i = self.idx(self.len);
        self.queue[i] = (at, low);
        self.len += 1;
    }
}

impl Device for IrReceiver {
    const IR_RECEIVER: bool = true;
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_SUPPLY_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_SUPPLY_V);

    fn new(params: &Params<'_>) -> Result<IrReceiver, Error> {
        let delay_ps = match params.int("delay_ps") {
            None => DEFAULT_DELAY_PS,
            Some(ps) if ps > 0 => ps as u64,
            Some(_) => return Err(Error("ir_receiver delay must be positive")),
        };
        let stretch_ps = match params.int("stretch_ps") {
            None => DEFAULT_STRETCH_PS,
            Some(ps) if ps >= 0 => ps as u64,
            Some(_) => return Err(Error("ir_receiver stretch is negative")),
        };
        let quiescent_na = params.int("quiescent_na").unwrap_or(DEFAULT_QUIESCENT_NA);
        if quiescent_na < 0 {
            return Err(Error("ir_receiver quiescent_current is negative"));
        }
        Ok(IrReceiver {
            delay_ps,
            stretch_ps,
            quiescent_a: quiescent_na as f64 * 1e-9,
            powered: false,
            room_on: false,
            out_low: false,
            queue: [(Time::ZERO, false); CAP],
            head: 0,
            len: 0,
            reached: Time::ZERO,
        })
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        if self.len == 0 {
            self.reached = limit;
            return None;
        }
        let (at, low) = self.queue[usize::from(self.head)];
        if at > limit {
            self.reached = limit;
            return None;
        }
        self.head = ((usize::from(self.head) + 1) % CAP) as u8;
        self.len -= 1;
        self.out_low = low;
        self.reached = at;
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::new([if self.out_low {
            Drive::Low
        } else {
            Drive::PullUp
        }])
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: self.quiescent_a,
            holds_above_v: MIN_SUPPLY_V,
        }
    }

    /// Keeps the faded quiescent curve below [`MIN_SUPPLY_V`] so a rail held only by pin leakage
    /// (such as a supply pin during MCU reset) settles near 0 V instead of floating into brown-out.
    fn released_draw(&self) -> Draw {
        self.draw()
    }

    fn supply_released(&mut self) {
        self.powered = false;
        self.out_low = false;
        self.head = 0;
        self.len = 0;
    }

    fn supply_powered(&mut self, _levels: Levels) {
        self.powered = true;
        self.out_low = false;
        self.head = 0;
        self.len = 0;
        if self.room_on {
            self.push(Self::later(self.reached, self.delay_ps), true);
        }
    }

    fn ir_light(&mut self, at: Time, on: bool) {
        if on == self.room_on {
            return;
        }
        self.room_on = on;
        if !self.powered {
            return;
        }
        if on {
            let edge_at = Self::later(at, self.delay_ps);
            if let Some((prev_at, false)) = self.back()
                && prev_at >= edge_at
            {
                self.len -= 1;
                return;
            }
            if !self.last_low() {
                self.push(edge_at, true);
            }
        } else if self.last_low() {
            self.push(
                Self::later(at, self.delay_ps.saturating_add(self.stretch_ps)),
                false,
            );
        }
    }
}
