//! What the touch controllers share: a finger's point, as a touch event gives it, and the pulse
//! on `INT` that tells the host to read it. The `model.rs` of `cst816` and that of `cst9217` each
//! include this file.

use orbe_model::{Drive, Fields, Time};

/// How long INT stays low after the 1 ps fall. A guess.
pub const INT_PULSE_PS: u64 = 100_000_000;

/// One point of a touch: the finger is down at `(x, y)`, or up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: u16,
    pub y: u16,
    pub down: bool,
}

impl Point {
    pub fn of(fields: Fields<'_>) -> Option<Point> {
        Some(Point {
            x: u16::try_from(fields.int("x")?).ok()?,
            y: u16::try_from(fields.int("y")?).ok()?,
            down: fields.bool("down")?,
        })
    }
}

/// `INT`, open drain: low for [`INT_PULSE_PS`] from 1 ps after each report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntPulse {
    drive: Drive,
    /// INT falls at this time.
    low: Option<Time>,
    /// INT releases at this time.
    high: Option<Time>,
}

impl IntPulse {
    pub const fn released() -> IntPulse {
        IntPulse {
            drive: Drive::Off,
            low: None,
            high: None,
        }
    }

    pub fn drive(&self) -> Drive {
        self.drive
    }

    /// When INT changes next.
    pub fn next(&self) -> Option<Time> {
        [self.low, self.high].into_iter().flatten().min()
    }

    /// Makes the changes due at `at`.
    pub fn run(&mut self, at: Time) {
        if self.low == Some(at) {
            self.low = None;
            self.drive = Drive::Low;
        }
        if self.high == Some(at) {
            self.high = None;
            if self.low.is_none() {
                self.drive = Drive::Off;
            }
        }
    }

    /// INT falls 1 ps after `at`, or stays low longer when it is already low.
    pub fn pulse(&mut self, at: Time) {
        let fall = Time::from_ps(at.as_ps().saturating_add(1));
        let rise = Time::from_ps(fall.as_ps().saturating_add(INT_PULSE_PS));
        let already = self.drive == Drive::Low || self.low.is_some();
        if !already {
            self.low = Some(fall);
        }
        self.high = Some(match self.high {
            Some(old) if already => old.max(rise),
            _ => rise,
        });
    }

    /// INT releases 1 ps after `at`, as a reset or a lost supply leaves it.
    pub fn release(&mut self, at: Time) {
        self.low = None;
        if self.drive == Drive::Low || self.high.is_some() {
            self.high = at.as_ps().checked_add(1).map(Time::from_ps);
        }
    }
}
