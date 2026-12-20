//! Held readings close to a part's limit, the `near` marks of a run.
//!
//! A reading is held while it stays within [`HOLD_SHARE`] of its size for at least
//! [`HOLD_PS`], so an edge, ripple, a spike or a supply's ramp through its minimum does not
//! count. Only the safe side counts, since a reading past its limit already warns. A held
//! reading is near when its margin to the limit is within [`NEAR_SHARE`] of the limit's scale,
//! as `docs/engine/bars.md` sets the near band: the limit itself, the part's supply for a logic
//! threshold, or the rail margin for a pin's window.

use orbe_model::Time;
use serde::Serialize;

use crate::diagnostic::significant;
use crate::name::Ref;

/// A held reading within this share of its limit's scale is near, 10 times the reading bar.
pub const NEAR_SHARE: f64 = 0.10;

/// A reading moving less than this share of its size, or of the limit's scale when that is
/// larger, is held.
pub(crate) const HOLD_SHARE: f64 = 0.005;

/// How long a reading stays within [`HOLD_SHARE`] before it counts as held: 1 ms.
pub(crate) const HOLD_PS: u64 = 1_000_000_000;

/// Which limit a near reading is close to, named by the warning that limit raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// A current rating, `rating.current`.
    Current,
    /// A power rating, `rating.power`.
    Power,
    /// A pin's or a supply's rated voltage ceiling, its absolute maximum, `rating.voltage`.
    VoltageHigh,
    /// The top of a part's operating range, such as a supply's recommended maximum or a
    /// motor's rated voltage, `rating.voltage`.
    OperatingHigh,
    /// A pin's floor under its ground, `rating.voltage`.
    VoltageLow,
    /// A supply's minimum, `rating.supply_low`.
    SupplyMin,
    /// A logic input's guaranteed `VIH`, from above, `chip.input_level`.
    LogicHigh,
    /// A logic input's guaranteed `VIL`, from below, `chip.input_level`.
    LogicLow,
}

impl Limit {
    /// The warning the reading raises once past the limit.
    pub fn code(self) -> &'static str {
        match self {
            Limit::Current => "rating.current",
            Limit::Power => "rating.power",
            Limit::VoltageHigh | Limit::OperatingHigh | Limit::VoltageLow => "rating.voltage",
            Limit::SupplyMin => "rating.supply_low",
            Limit::LogicHigh | Limit::LogicLow => "chip.input_level",
        }
    }

    /// The reading's unit.
    pub fn unit(self) -> &'static str {
        match self {
            Limit::Current => "A",
            Limit::Power => "W",
            _ => "V",
        }
    }

    /// The side the limit is on: `true` when the reading sits under it.
    pub fn under(self) -> bool {
        matches!(
            self,
            Limit::Current
                | Limit::Power
                | Limit::VoltageHigh
                | Limit::OperatingHigh
                | Limit::LogicLow
        )
    }
}

/// One near reading: the closest a held reading came to its limit in a run, on its safe side.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub limit: Limit,
    /// The pin or quantity the reading is of, as the warning past the limit names it.
    pub subject: Ref,
    /// The reading, in the limit's unit.
    pub reading: f64,
    /// The limit's value there, in its unit.
    pub value: f64,
    /// The margin to the limit as a share of its scale, from 0 to [`NEAR_SHARE`].
    pub share: f64,
    /// When the held span the reading came closest in began.
    pub at: Time,
}

impl Near {
    /// One line, such as `#u1.pin.VCC held 4.75 V, 5.5% over its 4.5 V minimum`.
    pub fn message_in(&self, namer: &dyn Fn(&Ref) -> String) -> String {
        let unit = self.limit.unit();
        let side = match self.limit {
            Limit::Current | Limit::Power => "under its rated",
            Limit::VoltageHigh => "under its rated maximum of",
            Limit::OperatingHigh => "under its operating maximum of",
            Limit::VoltageLow => "over its rated floor of",
            Limit::SupplyMin => "over its minimum of",
            Limit::LogicHigh => "over its guaranteed high of",
            Limit::LogicLow => "under its guaranteed low of",
        };
        format!(
            "{} held {} {unit}, within {}% of the limit, {side} {} {unit}",
            namer(&self.subject),
            significant(self.reading),
            significant(self.share * 100.0),
            significant(self.value),
        )
    }

    /// The JSON a run folder and a session carry, with `ref` named by `namer`.
    pub fn json_in(&self, namer: &dyn Fn(&Ref) -> String) -> serde_json::Value {
        serde_json::json!({
            "code": self.limit.code(),
            "limit": self.limit,
            "ref": namer(&self.subject),
            "reading": significant(self.reading),
            "value": significant(self.value),
            "unit": self.limit.unit(),
            "share": significant(self.share),
            "t_ps": self.at.as_ps(),
        })
    }
}

/// `{ "code", "limit", "ref", "reading", "value", "unit", "share", "t_ps" }`, by engine names.
impl Serialize for Near {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.json_in(&|r| r.to_string()).serialize(serializer)
    }
}

/// The closest a reading came to one limit in its held spans so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct Approach {
    /// The reading the current span holds to, and when the span began.
    anchor: Option<(f64, Time)>,
    /// The smallest share in the current span, with its reading and limit.
    span: Option<Closest>,
    /// The smallest share in any span held for [`HOLD_PS`].
    best: Option<Closest>,
}

#[derive(Clone, Copy, Debug)]
struct Closest {
    share: f64,
    reading: f64,
    value: f64,
    at: Time,
}

impl Approach {
    /// One sample at `at`: `reading` against `value`, the limit, with `margin` its distance on
    /// the safe side, negative past it, and `scale` what near is a share of.
    pub(crate) fn sample(&mut self, at: Time, reading: f64, value: f64, margin: f64, scale: f64) {
        if !(reading.is_finite() && margin.is_finite() && scale.is_finite()) || scale <= 0.0 {
            self.anchor = None;
            self.span = None;
            return;
        }
        let band = HOLD_SHARE * reading.abs().max(scale);
        let since = match self.anchor {
            Some((anchor, since)) if (reading - anchor).abs() <= band => since,
            _ => {
                self.anchor = Some((reading, at));
                self.span = None;
                at
            }
        };
        if margin >= 0.0 {
            let share = margin / scale;
            if self.span.is_none_or(|span| share < span.share) {
                self.span = Some(Closest {
                    share,
                    reading,
                    value,
                    at: since,
                });
            }
        }
        if at.as_ps().saturating_sub(since.as_ps()) >= HOLD_PS
            && let Some(span) = self.span
            && self.best.is_none_or(|best| span.share < best.share)
        {
            self.best = Some(span);
        }
    }

    /// Forgets the current span, as a reading that leaves its limit's watch does.
    pub(crate) fn break_span(&mut self) {
        self.anchor = None;
        self.span = None;
    }

    /// The near mark, when the closest held reading is within [`NEAR_SHARE`].
    pub(crate) fn near(&self, limit: Limit, subject: &Ref) -> Option<Near> {
        let best = self.best?;
        (best.share <= NEAR_SHARE).then(|| Near {
            limit,
            subject: subject.clone(),
            reading: best.reading,
            value: best.value,
            share: best.share,
            at: best.at,
        })
    }
}

/// Sorts near marks by subject, then limit, so a run folder lists them the same every time.
pub(crate) fn sort(near: &mut [Near]) {
    near.sort_by(|a, b| {
        a.subject
            .to_string()
            .cmp(&b.subject.to_string())
            .then(a.limit.cmp(&b.limit))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Time {
        Time::from_ps(n * 1_000_000_000)
    }

    #[test]
    fn a_reading_held_for_a_millisecond_inside_the_band_is_near() {
        let mut a = Approach::default();
        for t in 0..=2 {
            a.sample(ms(t), 4.75, 4.5, 0.25, 4.5);
        }
        let near = a.near(
            Limit::SupplyMin,
            &Ref::Net(crate::name::Name::new("vcc").unwrap()),
        );
        let near = near.expect("near");
        assert!((near.share - 0.25 / 4.5).abs() < 1e-12);
        assert_eq!(near.at, ms(0));
    }

    #[test]
    fn a_reading_that_never_holds_is_not_near() {
        let mut a = Approach::default();
        for t in 0..20 {
            let v = if t % 2 == 0 { 4.6 } else { 5.0 };
            a.sample(Time::from_ps(t * 100_000_000), v, 4.5, v - 4.5, 4.5);
        }
        assert!(
            a.near(
                Limit::SupplyMin,
                &Ref::Net(crate::name::Name::new("vcc").unwrap())
            )
            .is_none()
        );
    }

    #[test]
    fn a_held_reading_far_from_its_limit_is_not_near() {
        let mut a = Approach::default();
        for t in 0..=2 {
            a.sample(ms(t), 5.0, 4.0, 1.0, 4.0);
        }
        assert!(
            a.near(
                Limit::SupplyMin,
                &Ref::Net(crate::name::Name::new("vcc").unwrap())
            )
            .is_none()
        );
    }
}
