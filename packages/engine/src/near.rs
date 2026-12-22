//! Held readings close to a part's limit, the `near` marks of a run.
//!
//! A reading is held while it stays within [`HOLD_SHARE`] of its size for at least
//! [`HOLD_PS`], so an edge, ripple, a spike or a supply's ramp through its minimum does not
//! count. Only the safe side counts, since a reading past its limit already warns. A held
//! reading is near when its margin to the limit is within [`NEAR_SHARE`] of the limit's scale,
//! as `docs/engine/bars.md` sets the near band: the limit itself, the part's supply for a logic
//! threshold, or the rail margin for a pin's window.
//!
//! A pin's floor and ceiling make one window, such as a supply's 3.0 V minimum and its 3.6 V
//! maximum. When the two near bands overlap, [`split`] splits the window at its middle, so a
//! reading at the middle is near neither end and each end marks only its own half.

use orbe_model::Time;
use serde::Serialize;

use crate::diagnostic::{apart, significant};
use crate::name::Ref;

/// A held reading within this share of its limit's scale is near, 10 times the reading bar.
pub const NEAR_SHARE: f64 = 0.10;

/// A reading moving less than this share of its size, or of the limit's scale when that is
/// larger, is held.
pub(crate) const HOLD_SHARE: f64 = 0.005;

/// How long a reading stays within [`HOLD_SHARE`] before it counts as held: 1 ms.
pub(crate) const HOLD_PS: u64 = 1_000_000_000;

/// A reading within this share of a split window's middle sits at the middle: the reading bar,
/// 1%, since a held reading is good to no closer.
pub(crate) const MIDDLE_SHARE: f64 = 0.01;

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
    /// A quarter of the shortest gap of a line's clock, which the line's edge passes but would
    /// not with twice its wiring, `net.slow_edge`.
    Edge,
    /// The I2C specification's rise time for the mode a line's clock runs in, which the line's
    /// rise passes but would not with twice its wiring, `net.slow_edge`.
    I2cRise,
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
            Limit::Edge | Limit::I2cRise => "net.slow_edge",
        }
    }

    /// The reading's unit.
    pub fn unit(self) -> &'static str {
        match self {
            Limit::Current => "A",
            Limit::Power => "W",
            Limit::Edge | Limit::I2cRise => "s",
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
                | Limit::Edge
                | Limit::I2cRise
        )
    }
}

/// One near reading: the closest a held reading came to its limit in a run, on its safe side.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub limit: Limit,
    /// The pin or quantity the reading is of, as the warning past the limit names it.
    pub subject: Ref,
    /// The pin the reading is over, for a limit between two pins of a part.
    pub over: Option<Ref>,
    /// The reading, in the limit's unit.
    pub reading: f64,
    /// The limit's value there, in its unit.
    pub value: f64,
    /// The margin to the limit as a share of its scale, from 0 to [`NEAR_SHARE`]. An edge's is
    /// the share of its limit it has left, which may be more.
    pub share: f64,
    /// When the held span the reading came closest in began.
    pub at: Time,
}

impl Near {
    /// One line, such as `#u1.pin.VCC held 4.75 V, 5.5% over its 4.5 V minimum`.
    pub fn message_in(&self, namer: &dyn Fn(&Ref) -> String) -> String {
        let edge = matches!(self.limit, Limit::Edge | Limit::I2cRise);
        let scale = if edge { 1e9 } else { 1.0 };
        let (reading, value) = apart(self.reading * scale, self.value * scale);
        if self.limit == Limit::Edge {
            return format!(
                "{} has its slowest edge take {reading} ns of the {value} ns a quarter of its clock's shortest gap allows, so twice its wiring would take it past",
                namer(&self.subject),
            );
        }
        if self.limit == Limit::I2cRise {
            let rule = crate::edges::I2cMode::of_rise(self.value).map_or(
                crate::edges::EdgeRule::QuarterGap,
                crate::edges::EdgeRule::I2c,
            );
            return format!(
                "{} has its slowest edge rise from 0.3 to 0.7 of a step in {reading} ns of the {value} ns {}, so twice its wiring would take it past",
                namer(&self.subject),
                rule.allows(),
            );
        }
        let unit = self.limit.unit();
        let side = match self.limit {
            Limit::Current | Limit::Power => "under its rated",
            Limit::VoltageHigh => "under its rated maximum of",
            Limit::OperatingHigh => "under its operating maximum of",
            Limit::VoltageLow => "over its rated floor of",
            Limit::SupplyMin => "over its minimum of",
            Limit::LogicHigh => "over its guaranteed high of",
            Limit::LogicLow => "under its guaranteed low of",
            Limit::Edge | Limit::I2cRise => "under its limit of",
        };
        let over = self
            .over
            .as_ref()
            .map_or_else(String::new, |over| format!(" over {}", namer(over)));
        format!(
            "{} held {reading} {unit}{over}, within {}% of the limit, {side} {value} {unit}",
            namer(&self.subject),
            significant(self.share * 100.0),
        )
    }

    /// The JSON a run folder and a session carry, with `ref` named by `namer` and full numbers.
    pub fn json_in(&self, namer: &dyn Fn(&Ref) -> String) -> serde_json::Value {
        let mut json = serde_json::json!({
            "code": self.limit.code(),
            "limit": self.limit,
            "ref": namer(&self.subject),
            "reading": self.reading,
            "value": self.value,
            "unit": self.limit.unit(),
            "share": self.share,
            "t_ps": self.at.as_ps(),
        });
        if let Some(over) = &self.over {
            json["over"] = namer(over).into();
        }
        json
    }
}

/// `{ "code", "limit", "ref", "reading", "value", "unit", "share", "t_ps" }`, by engine names,
/// with `over` when the reading is over another pin of the part.
impl Serialize for Near {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.json_in(&|r| r.to_string()).serialize(serializer)
    }
}

/// The pin or quantity a limit bounds, and the pin the reading is over when that is not the
/// part's own ground.
pub(crate) type Reading<'a> = (&'a Ref, Option<&'a Ref>);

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
    /// What the share is of.
    scale: f64,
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
                    scale,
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
    pub(crate) fn near(&self, limit: Limit, (subject, over): Reading) -> Option<Near> {
        let best = self.best?;
        (best.share <= NEAR_SHARE).then(|| Near {
            limit,
            subject: subject.clone(),
            over: over.cloned(),
            reading: best.reading,
            value: best.value,
            share: best.share,
            at: best.at,
        })
    }
}

/// The near marks of `limits`, each a limit with the pin or quantity it bounds and its
/// approach. Where a floor and a ceiling on one pin have near bands that overlap, the window
/// between them splits at its middle: the floor's mark stands only for a reading under the
/// middle, and the ceiling's only for one over it, each by more than [`MIDDLE_SHARE`] of the
/// middle. A DevKitC's 3.3 V module supply between its 3.0 V minimum and 3.6 V maximum is
/// near neither.
pub(crate) fn split(limits: &[(Limit, Reading, &Approach)]) -> Vec<Near> {
    limits
        .iter()
        .filter_map(|&(limit, subject, approach)| {
            let near = approach.near(limit, subject)?;
            let own = approach.best?;
            let halved = limits
                .iter()
                .any(|&(other, other_subject, other_approach)| {
                    if other_subject != subject || other.under() == limit.under() {
                        return false;
                    }
                    let Some(theirs) = other_approach.best else {
                        return false;
                    };
                    let (floor, ceiling) = if limit.under() {
                        (theirs, own)
                    } else {
                        (own, theirs)
                    };
                    let overlap = floor.value + NEAR_SHARE * floor.scale
                        > ceiling.value - NEAR_SHARE * ceiling.scale;
                    if floor.value >= ceiling.value || !overlap {
                        return false;
                    }
                    let middle = (floor.value + ceiling.value) / 2.0;
                    let past = MIDDLE_SHARE * middle.abs();
                    if limit.under() {
                        near.reading <= middle + past
                    } else {
                        near.reading >= middle - past
                    }
                });
            (!halved).then_some(near)
        })
        .collect()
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

    /// Text shows as many digits as tell a reading from its limit, and JSON gives both in full.
    #[test]
    fn a_near_reading_never_prints_as_its_limit() {
        let near = |limit, reading, value| Near {
            limit,
            subject: Ref::Net(crate::name::Name::new("vcc").unwrap()),
            over: None,
            reading,
            value,
            share: 0.0000692,
            at: ms(0),
        };
        let namer = |subject: &Ref| subject.to_string();
        for (limit, reading, value, shown) in [
            (Limit::OperatingHigh, 5.999585, 6.0, "held 5.9996 V, "),
            (Limit::OperatingHigh, 5.999585, 6.0, "maximum of 6 V"),
            (Limit::SupplyMin, 4.5, 4.4996, "minimum of 4.4996 V"),
            (Limit::VoltageHigh, 5.123456, 5.5, "held 5.12 V, "),
            (Limit::VoltageHigh, 5.5, 5.5, "held 5.5 V, "),
            (
                Limit::Edge,
                99.99e-9,
                100e-9,
                "take 99.99 ns of the 100 ns ",
            ),
        ] {
            let said = near(limit, reading, value).message_in(&namer);
            assert!(said.contains(shown), "{said}");
        }
        let json = near(Limit::OperatingHigh, 5.999585, 6.0).json_in(&namer);
        assert_eq!(json["reading"], 5.999585);
        assert_eq!(json["share"], 0.0000692);
    }

    #[test]
    fn a_reading_held_for_a_millisecond_inside_the_band_is_near() {
        let mut a = Approach::default();
        for t in 0..=2 {
            a.sample(ms(t), 4.75, 4.5, 0.25, 4.5);
        }
        let near = a.near(
            Limit::SupplyMin,
            (&Ref::Net(crate::name::Name::new("vcc").unwrap()), None),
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
                (&Ref::Net(crate::name::Name::new("vcc").unwrap()), None)
            )
            .is_none()
        );
    }

    fn held(reading: f64, value: f64, scale: f64) -> Approach {
        let mut a = Approach::default();
        for t in 0..=2 {
            a.sample(ms(t), reading, value, (reading - value).abs(), scale);
        }
        a
    }

    fn marks(reading: f64) -> Vec<Limit> {
        let pin = Ref::Net(crate::name::Name::new("vdd").unwrap());
        let other = Ref::Net(crate::name::Name::new("other").unwrap());
        let (min, max) = (held(reading, 3.0, 3.0), held(reading, 3.6, 3.6));
        let alone = held(reading, 3.6, 3.6);
        let found = split(&[
            (Limit::SupplyMin, (&pin, None), &min),
            (Limit::VoltageHigh, (&pin, None), &max),
            (Limit::VoltageHigh, (&other, None), &alone),
        ]);
        found
            .iter()
            .filter(|near| near.subject == pin)
            .map(|near| near.limit)
            .collect()
    }

    /// A 3.0 V minimum and a 3.6 V maximum have near bands from 3.0 V to 3.3 V and from 3.24 V
    /// to 3.6 V, which overlap. The window splits at 3.3 V.
    #[test]
    fn a_window_whose_bands_overlap_splits_at_its_middle() {
        assert_eq!(marks(3.3), []);
        assert_eq!(marks(3.31), []);
        assert_eq!(marks(3.25), [Limit::SupplyMin]);
        assert_eq!(marks(3.35), [Limit::VoltageHigh]);
        assert_eq!(marks(3.1), [Limit::SupplyMin]);
        assert_eq!(marks(3.5), [Limit::VoltageHigh]);
    }

    /// A window whose bands do not overlap, 4.5 V to 5.5 V, keeps each band whole.
    #[test]
    fn a_wide_window_keeps_both_bands() {
        let pin = Ref::Net(crate::name::Name::new("vcc").unwrap());
        let (min, max) = (held(4.9, 4.5, 4.5), held(4.9, 5.5, 5.5));
        let found = split(&[
            (Limit::SupplyMin, (&pin, None), &min),
            (Limit::OperatingHigh, (&pin, None), &max),
        ]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].limit, Limit::SupplyMin);
        let other = split(&[(Limit::SupplyMin, (&pin, None), &held(4.9, 4.5, 4.5))]);
        assert_eq!(found, other);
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
                (&Ref::Net(crate::name::Name::new("vcc").unwrap()), None)
            )
            .is_none()
        );
    }
}
