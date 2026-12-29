use crate::{Drive, Time};

/// The tearing effect output of a display controller, `TE`: a pulse at each refresh of the
/// glass, which a sketch waits on before it writes the next picture. Its controller says when it
/// runs, and low is its level at rest.
///
/// It gives 60 pulses a second, each high for [`HIGH_PS`](Self::HIGH_PS). The first rises one
/// low after the line starts. Where in the refresh a command lands is not known, so that phase is
/// an estimate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TearingLine {
    runs: bool,
    high: bool,
    /// The next edge.
    next: Option<Time>,
}

impl TearingLine {
    /// One refresh at 60 Hz.
    pub const PERIOD_PS: u64 = 16_666_666_667;
    /// 1 ms, the shortest high the ST77916's sheet allows (V1.0, section 9.5.2). A sketch that
    /// catches it catches a longer one.
    pub const HIGH_PS: u64 = 1_000_000_000;
    const LOW_PS: u64 = Self::PERIOD_PS - Self::HIGH_PS;

    /// Starts or stops the pulses at `at`. A line that already does as told is left alone. One
    /// stopped while high falls 1 ps later, at a stop.
    pub fn set(&mut self, at: Time, runs: bool) {
        if runs == self.runs {
            return;
        }
        self.runs = runs;
        self.next = if self.high {
            Some(Time::from_ps(at.as_ps() + 1))
        } else {
            runs.then(|| Time::from_ps(at.as_ps() + Self::LOW_PS))
        };
    }

    /// Runs to the next edge at or before `limit`, and gives its time.
    pub fn run_until(&mut self, limit: Time) -> Option<Time> {
        let at = self.next.filter(|&next| next <= limit)?;
        self.high = !self.high;
        let holds = if self.high {
            Self::HIGH_PS
        } else {
            Self::LOW_PS
        };
        self.next = self
            .runs
            .then(|| Time::from_ps(at.as_ps().saturating_add(holds)));
        Some(at)
    }

    pub fn drive(&self) -> Drive {
        if self.high { Drive::High } else { Drive::Low }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The edges of `line` up to `limit`: each time and the level from it on.
    fn edges(line: &mut TearingLine, limit: u64) -> Vec<(u64, Drive)> {
        std::iter::from_fn(|| {
            let at = line.run_until(Time::from_ps(limit))?;
            Some((at.as_ps(), line.drive()))
        })
        .collect()
    }

    #[test]
    fn a_line_stopped_and_started_in_one_instant_while_high_starts_over_low() {
        let mut line = TearingLine::default();
        line.set(Time::ZERO, true);
        let rise = TearingLine::PERIOD_PS - TearingLine::HIGH_PS;
        assert_eq!(edges(&mut line, rise), [(rise, Drive::High)]);
        line.set(Time::from_ps(rise + 5), false);
        line.set(Time::from_ps(rise + 5), true);
        assert_eq!(
            edges(&mut line, 2 * rise + 6),
            [(rise + 6, Drive::Low), (2 * rise + 6, Drive::High)]
        );
    }
}
