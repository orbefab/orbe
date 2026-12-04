//! A detent knob's two contacts, A and B, as a device. Each detent closes one contact to the
//! common C for a set time and opens it again. A turn clockwise closes A and a turn
//! counterclockwise closes B, so the contact that closes gives the direction and the two are
//! never closed at once. It is not a quadrature encoder, whose two contacts both change on
//! every detent.
//!
//! Which contact is clockwise is a guess. Two captures of a round display board's knob
//! (`docs/engine/netlist.md`, the switch section) saw each detent pull exactly one of its two
//! lines low and release it, and never both lines low at once, but did not record which way
//! the knob turned. This model names A clockwise.
//!
//! The knob turns toward the detent its live input `detents` names, one detent every
//! `detent_ps`. Each detent is the contact open for `detent_ps - low_ps`, then closed for
//! `low_ps`, so a turn of `n` detents from rest ends with its last contact opening `n` detent
//! times after the change, and between two detents the contact is open for at least
//! `detent_ps - low_ps`. A target that moves faster than that queues: the knob keeps its
//! cadence and plays every detent, as a hand turning the real knob makes one close and one
//! open a detent. A change while a contact is closed lets it open at its time, then heads for
//! the new target. A change during the open part of a detent that leaves the knob where it is
//! ends the turn there with no close.
//!
//! The knob starts at the detent its input holds at power-on, with both contacts open. A
//! target that is not a whole detent rounds to the nearest one, half away from zero.

use orbe_model::{Cx, Device, Drive, Drives, Error, Params, State, Stop, Time};

/// Which contact is closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closed {
    None,
    /// A, a detent clockwise.
    A,
    /// B, a detent counterclockwise.
    B,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetentKnob {
    /// Detents turned since the zero one, counted as each contact closes.
    detent: i64,
    /// The detent the knob turns toward.
    target: i64,
    /// The time the knob has reached.
    reached: Time,
    closed: Closed,
    /// The time the closed contact opens, or the time the next one closes while the knob is
    /// short of its target.
    next: Option<Time>,
    /// Picoseconds a contact stays closed for one detent.
    low_ps: u64,
    /// Picoseconds the contacts stay open before a detent closes one.
    open_ps: u64,
}

impl DetentKnob {
    /// The detent nearest `detents`.
    fn detent_of(detents: f64) -> i64 {
        // A finite f64 past the i64 range saturates. No knob turns that far in a run.
        detents.round() as i64
    }
}

impl State for DetentKnob {}

impl Device for DetentKnob {
    const INPUTS: &'static [&'static str] = &["detents"];

    /// `low_ps` is the time one detent holds its contact closed, `detent_ps` the time a detent
    /// takes, above `low_ps`, and `start` the detent the knob starts on.
    fn new(params: &Params<'_>) -> Result<DetentKnob, Error> {
        let low_ps = params
            .int("low_ps")
            .filter(|&ps| ps > 0)
            .ok_or(Error("a detent knob needs a positive low_ps"))?;
        let detent_ps = params
            .int("detent_ps")
            .filter(|&ps| ps > low_ps)
            .ok_or(Error("a detent knob's detent_ps is above its low_ps"))?;
        let start = params.int("start").unwrap_or(0);
        Ok(DetentKnob {
            detent: start,
            target: start,
            reached: Time::ZERO,
            closed: Closed::None,
            next: None,
            low_ps: low_ps as u64,
            open_ps: (detent_ps - low_ps) as u64,
        })
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        if limit <= self.reached {
            return None;
        }
        // No change of the input falls inside `(reached, limit]`, since the host lands the
        // device at each one, so the value at `limit` holds over the whole span.
        self.target = Self::detent_of(cx.input(0));
        loop {
            if self.next.is_none() && self.detent != self.target {
                debug_assert_eq!(self.closed, Closed::None);
                self.next = Some(Time::from_ps(self.reached.as_ps() + self.open_ps));
            }
            let Some(at) = self.next.filter(|&at| at <= limit) else {
                self.reached = limit;
                return None;
            };
            self.reached = at;
            if self.closed == Closed::None {
                let closed = match self.target.cmp(&self.detent) {
                    std::cmp::Ordering::Greater => Closed::A,
                    std::cmp::Ordering::Less => Closed::B,
                    std::cmp::Ordering::Equal => {
                        // The target came back before this detent closed: no detent.
                        self.next = None;
                        continue;
                    }
                };
                self.closed = closed;
                self.detent += (self.target - self.detent).signum();
                self.next = Some(Time::from_ps(at.as_ps() + self.low_ps));
            } else {
                self.closed = Closed::None;
                self.next =
                    (self.detent != self.target).then(|| Time::from_ps(at.as_ps() + self.open_ps));
            }
            return Some(Stop {
                at,
                sample: false,
                record: false,
            });
        }
    }

    fn drive(&self) -> Drives {
        let contact = |closed: bool| if closed { Drive::Low } else { Drive::Off };
        Drives::new([
            contact(self.closed == Closed::A),
            contact(self.closed == Closed::B),
        ])
    }
}
