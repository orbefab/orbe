/// A point on the simulation timeline, in integer picoseconds from t = 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize), serde(transparent))]
pub struct Time(u64);

impl Time {
    pub const ZERO: Time = Time(0);

    pub const fn from_ps(ps: u64) -> Time {
        Time(ps)
    }

    pub const fn as_ps(self) -> u64 {
        self.0
    }
}
