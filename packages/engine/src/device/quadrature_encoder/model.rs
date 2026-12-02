//! An incremental rotary encoder's two contacts, A and B, as a device. Each contact closes to
//! the common C or opens. The shaft turns by quarter steps of the 2-bit Gray code, one contact
//! change a step, and slews toward the detent its live input `detents` names.
//!
//! The Alps EC11E series sheet (catalog "EC11E Series", update 2510) gives the code. Its output
//! wave for the 30-detent, 15-pulse type (product page EC11E15244G1, figure "Output Wave")
//! shows, turning clockwise, A changing before B, and a detent stability point where both are
//! OFF, then the next one where both are ON. So clockwise from both open the code runs, as
//! (A, B) with 1 open: 11, 01, 00, 10, 11. A full cycle is one pulse, four quarter steps, and
//! a 15-pulse, 30-detent shaft makes two quarter steps a detent. Counterclockwise plays the
//! same code backward. Every step moves one quarter, so one contact changes at a time, also
//! when the target reverses partway through a detent.
//!
//! The shaft starts at the detent the input holds at power-on, with no steps, and makes no
//! step until the input changes. A changed input starts the shaft one quarter step after the
//! change, and each later step follows a quarter step after the one before it, so a turn of
//! `n` detents ends `n` detent times after the change. A change while the shaft moves keeps
//! that cadence and steps toward the new target. A target that is not a whole number of
//! quarter steps rounds to the nearest one, half away from zero.

use orbe_model::{Cx, Device, Drive, Drives, Error, Params, Shows, State, Stop, Time, View};

/// Millidegrees in one turn.
const TURN_MDEG: i64 = 360_000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuadratureEncoder {
    /// Quarter steps turned since the zero detent. The Gray-code phase is this modulo 4.
    quarter: i64,
    /// The quarter step the shaft slews toward.
    target: i64,
    /// The time the shaft has reached.
    reached: Time,
    /// The time of the next quarter step, while the shaft is short of its target.
    next: Option<Time>,
    /// Picoseconds a quarter step takes.
    quarter_ps: u64,
    /// Quarter steps a detent, 4 times the pulses a turn over the detents a turn.
    quarters_per_detent: i64,
    /// Quarter steps a turn, 4 times the pulses a turn.
    quarters_per_turn: i64,
}

impl QuadratureEncoder {
    /// The quarter step nearest `detents` detents from the zero one.
    fn quarter_of(&self, detents: f64) -> i64 {
        let quarters = (detents * self.quarters_per_detent as f64).round();
        // A finite f64 past the i64 range saturates. No shaft slews that far in a run.
        quarters as i64
    }

    /// The angle `quarter` quarter steps from zero, in millidegrees, saturated to `i32`.
    fn mdeg(&self, quarter: i64) -> i32 {
        let mdeg = i128::from(quarter) * i128::from(TURN_MDEG) / i128::from(self.quarters_per_turn);
        mdeg.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32
    }

    /// The quarter step the shaft is on at `at`, counting the steps it makes after `reached`
    /// toward the target it last read.
    fn quarter_at(&self, at: Time) -> i64 {
        let Some(next) = self.next.filter(|&next| next <= at) else {
            return self.quarter;
        };
        let behind = self.target.abs_diff(self.quarter);
        let made = 1 + (at.as_ps() - next.as_ps()) / self.quarter_ps;
        let made = made.min(behind) as i64;
        self.quarter + made * (self.target - self.quarter).signum()
    }

    /// Whether contact A and contact B are open on `quarter`.
    pub(crate) fn open(quarter: i64) -> (bool, bool) {
        match quarter.rem_euclid(4) {
            0 => (true, true),
            1 => (false, true),
            2 => (false, false),
            _ => (true, false),
        }
    }
}

impl State for QuadratureEncoder {}

impl Device for QuadratureEncoder {
    const SHOWS: Shows = Shows::Angle;
    const INPUTS: &'static [&'static str] = &["detents"];

    /// `pulses_per_turn` and `detents_per_turn` are the sheet's counts, `detent_ps` the time a
    /// detent takes, and `start` the quarter step the shaft starts on.
    fn new(params: &Params<'_>) -> Result<QuadratureEncoder, Error> {
        let pulses = params
            .int("pulses_per_turn")
            .filter(|&n| n > 0)
            .ok_or(Error(
                "a quadrature encoder needs a positive pulses_per_turn",
            ))?;
        let detents = params
            .int("detents_per_turn")
            .filter(|&n| n > 0)
            .ok_or(Error(
                "a quadrature encoder needs a positive detents_per_turn",
            ))?;
        if (4 * pulses) % detents != 0 {
            return Err(Error(
                "a quadrature encoder's detents_per_turn divides 4 times its pulses_per_turn",
            ));
        }
        let quarters_per_detent = 4 * pulses / detents;
        let detent_ps = params
            .int("detent_ps")
            .filter(|&ps| ps > 0)
            .ok_or(Error("a quadrature encoder needs a positive detent_ps"))?;
        let quarter_ps = (detent_ps as u64 / quarters_per_detent as u64).max(1);
        let start = params.int("start").unwrap_or(0);
        Ok(QuadratureEncoder {
            quarter: start,
            target: start,
            reached: Time::ZERO,
            next: None,
            quarter_ps,
            quarters_per_detent,
            quarters_per_turn: 4 * pulses,
        })
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        if limit <= self.reached {
            return None;
        }
        // No change of the input falls inside `(reached, limit]`, since the host lands the
        // device at each one, so the value at `limit` holds over the whole span.
        self.target = self.quarter_of(cx.input(0));
        if self.quarter == self.target {
            self.next = None;
        } else if self.next.is_none() {
            self.next = Some(Time::from_ps(self.reached.as_ps() + self.quarter_ps));
        }
        let Some(at) = self.next.filter(|&at| at <= limit) else {
            self.reached = limit;
            return None;
        };
        self.quarter += (self.target - self.quarter).signum();
        self.reached = at;
        self.next =
            (self.quarter != self.target).then(|| Time::from_ps(at.as_ps() + self.quarter_ps));
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        let (a, b) = Self::open(self.quarter);
        let contact = |open: bool| if open { Drive::Off } else { Drive::Low };
        Drives::new([contact(a), contact(b)])
    }

    fn view(&self) -> View<'_> {
        View::Degrees(self.mdeg(self.quarter))
    }

    fn angle_at(&self, at: Time) -> Option<i32> {
        Some(self.mdeg(self.quarter_at(at)))
    }
}
