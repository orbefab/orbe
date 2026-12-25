//! Durations as picoseconds: `500ms`, `1.5ms`, `20us` and `2min` parse with integer arithmetic.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A span of simulated time, in picoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Duration(u64);

const UNITS: &[(&str, u32)] = &[
    ("ps", 0),
    ("ns", 3),
    ("us", 6),
    ("µs", 6),
    ("ms", 9),
    ("s", 12),
];

impl Duration {
    pub const fn from_ps(ps: u64) -> Duration {
        Duration(ps)
    }

    pub const fn from_ms(ms: u64) -> Duration {
        Duration(ms * 1_000_000_000)
    }

    pub fn as_ps(self) -> u64 {
        self.0
    }

    /// Parses a number and a unit, such as `1.5ms`, or `2min`. A fraction of a picosecond is
    /// refused, and so is a bare `m`, which is milli in a scene.
    pub fn parse(text: &str) -> Result<Duration, String> {
        let split = text
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .ok_or_else(|| format!("`{text}` has no unit; write one such as `100ms`"))?;
        let (number, unit) = text.split_at(split);
        if unit == "m" {
            return Err(format!(
                "`{text}` could be minutes or milliseconds; write `{number}min` or `{number}ms`"
            ));
        }
        // A minute is 60 s, so it takes the exponent of `s`. No time prints in minutes.
        let (name, times) = if unit == "min" { ("s", 60) } else { (unit, 1) };
        let exponent = UNITS
            .iter()
            .find(|(unit, _)| *unit == name)
            .map(|(_, e)| *e)
            .ok_or_else(|| format!("`{unit}` is not a time unit; use ps, ns, us, ms, s or min"))?;
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        if whole.is_empty()
            || fraction.contains('.')
            || (number.contains('.') && fraction.is_empty())
        {
            return Err(format!("`{text}` is not a duration such as `1.5ms`"));
        }
        let fraction = fraction.trim_end_matches('0');
        let places = u32::try_from(fraction.len()).unwrap_or(u32::MAX);
        if places > exponent {
            return Err(format!("`{text}` is a fraction of a picosecond"));
        }
        let too_long = || format!("`{text}` is longer than a session can run");
        let scale = 10u64.pow(exponent);
        let whole: u64 = whole.parse().map_err(|_| too_long())?;
        let fraction: u64 = if fraction.is_empty() {
            0
        } else {
            fraction.parse::<u64>().map_err(|_| too_long())? * 10u64.pow(exponent - places)
        };
        whole
            .checked_mul(scale)
            .and_then(|ps| ps.checked_add(fraction))
            .and_then(|ps| ps.checked_mul(times))
            .map(Duration)
            .ok_or_else(too_long)
    }
}

/// The largest unit the time fills, exact: `100ms`, `1.5ms`, `100.06ms`, `0s`.
impl fmt::Display for Duration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (unit, exponent) = UNITS
            .iter()
            .rev()
            .filter(|(name, _)| *name != "µs")
            .find(|(_, e)| self.0 >= 10u64.pow(*e))
            .copied()
            .unwrap_or(("s", 12));
        let scale = 10u64.pow(exponent);
        let (whole, rest) = (self.0 / scale, self.0 % scale);
        if rest == 0 {
            return write!(f, "{whole}{unit}");
        }
        let digits = format!("{rest:0width$}", width = exponent as usize);
        write!(f, "{whole}.{}{unit}", digits.trim_end_matches('0'))
    }
}

/// A time of the session, exact, in ms below 1 s and in s from there: `100ms`, `0.02ms`,
/// `1.5s`. A step takes it back as written.
pub fn ms_text(ps: u64) -> String {
    let (unit, exponent) = if ps >= 1_000_000_000_000 || ps == 0 {
        ("s", 12)
    } else {
        ("ms", 9)
    };
    format!("{}{unit}", decimal(ps, exponent))
}

/// A time as text shows it, to three digits and never coarser than a whole ms: `76.1ms`,
/// `154ms`, `2.507s`. [`ms_text`] gives the exact time, for a command or an edge.
pub fn shown(ps: u64) -> String {
    ms_text(rounded(ps, coarsest(ps)))
}

/// [`shown`] with as many digits as tell it from `other`, so a step of 1 us at 100 ms reads
/// `100.001ms` beside `100ms`.
pub fn shown_beside(ps: u64, other: u64) -> String {
    let mut to = coarsest(ps);
    while ps != other && to > 1 && rounded(ps, to) == rounded(other, to) {
        to /= 10;
    }
    ms_text(rounded(ps, to))
}

/// What [`shown`] rounds `ps` to: its third digit, or 1 ms when that is finer.
fn coarsest(ps: u64) -> u64 {
    const MS: u64 = 1_000_000_000;
    let digits = ps.checked_ilog10().unwrap_or(0);
    10u64.pow(digits.saturating_sub(2)).min(MS)
}

fn rounded(ps: u64, to: u64) -> u64 {
    ps.saturating_add(to / 2) / to * to
}

/// A time of the session in ms, as `--json` gives it: the exact decimal read as a number.
pub fn ms_value(ps: u64) -> f64 {
    decimal(ps, 9).parse().expect("a decimal reads as a number")
}

/// `ps` over `10^exponent`, exact, with no trailing zeros.
fn decimal(ps: u64, exponent: u32) -> String {
    let scale = 10u64.pow(exponent);
    let (whole, rest) = (ps / scale, ps % scale);
    if rest == 0 {
        return whole.to_string();
    }
    let digits = format!("{rest:0width$}", width = exponent as usize);
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::{Duration, ms_text, ms_value, shown, shown_beside};

    #[test]
    fn a_time_shows_three_digits_and_every_whole_ms() {
        for (ps, text) in [
            (0, "0s"),
            (1, "0.000000001ms"),
            (20_000_000, "0.02ms"),
            (76_086_875_000, "76.1ms"),
            (100_060_000_000, "100ms"),
            (999_999_000_000, "1s"),
            (2_507_400_000_000, "2.507s"),
            (7_200_000_000_000_000, "7200s"),
        ] {
            assert_eq!(shown(ps), text, "{ps}");
        }
        assert_eq!(shown_beside(100_001_000_000, 100_000_000_000), "100.001ms");
        assert_eq!(shown_beside(126_000_000_000, 100_000_000_000), "126ms");
        assert_eq!(shown_beside(100_060_000_000, 0), "100ms");
    }

    #[test]
    fn a_time_prints_in_ms_or_s_and_reads_back_as_a_step() {
        for (ps, text) in [
            (0, "0s"),
            (20_000_000, "0.02ms"),
            (100_060_000_000, "100.06ms"),
            (1_500_000_000_000, "1.5s"),
            (76_086_875_000, "76.086875ms"),
            (1, "0.000000001ms"),
        ] {
            assert_eq!(ms_text(ps), text);
            assert_eq!(Duration::parse(text).map(Duration::as_ps), Ok(ps));
        }
        assert_eq!(ms_value(76_086_875_000), 76.086875);
        assert_eq!(ms_value(2_000_000_000_000), 2000.0);
    }
}
