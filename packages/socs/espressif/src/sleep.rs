//! A chip asleep, the same on both chips: when it may wake, what woke it and how far its time has
//! run while its cores stand.
//!
//! The RTC looks at its wake sources from [`Sleeping::looks`] on, which is the shortest sleep the
//! chip takes. From there on a source counts at the tick it comes up, the timer at its alarm and
//! a pad as its net moves. What wakes the chip first decides the cause, and the chip runs again
//! [`Sleeping::takes`] later, once its supplies and clocks are up.
//!
//! Both chips give these wake sources the same bits.

use crate::s3::Tick;

/// `RTC_EXT0_TRIG_EN` and its fellows, in the wake enable and the wake cause of both chips.
pub(crate) const EXT0: u32 = 1 << 0;
pub(crate) const EXT1: u32 = 1 << 1;
pub(crate) const GPIO: u32 = 1 << 2;
pub(crate) const TIMER: u32 = 1 << 3;
pub(crate) const WIFI: u32 = 1 << 5;

/// Whether `sources` has a wake source that can fire (`EXT1` and `GPIO` each need a pin, and
/// `WIFI` a station that listens for beacons).
pub(crate) fn any_wake(sources: u32, ext1_pads: u32, gpio_wake: bool, wifi_wake: bool) -> bool {
    let empty = (u32::from(ext1_pads == 0) * EXT1)
        | (u32::from(!gpio_wake) * GPIO)
        | (u32::from(!wifi_wake) * WIFI);
    sources & !empty != 0
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sleeping {
    /// Whether the digital core has lost its power, so the chip starts over as it wakes.
    pub(crate) deep: bool,
    /// The tick it fell asleep at.
    pub(crate) entered: Tick,
    /// The tick its time stands at.
    pub(crate) reached: Tick,
    /// The first tick the RTC looks at its wake sources, until it has.
    looks: Option<Tick>,
    /// When the RTC timer wakes it, if that comes later than `looks`.
    alarm: Option<Tick>,
    /// The RTC's slow clock cycles from what wakes it to its first instruction.
    pub(crate) takes: u64,
    /// The tick it runs again and the sources that were up, once one is.
    woken: Option<(Tick, u32)>,
}

/// What a sleeping chip does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// The RTC looks at its wake sources.
    Look(Tick),
    /// It wakes, for these sources.
    Wake(Tick, u32),
    /// It sleeps until a pad wakes it.
    Never,
}

impl Sleeping {
    /// A chip that falls asleep at `entered`, for `least` ticks at the least.
    pub(crate) fn new(
        deep: bool,
        entered: Tick,
        least: u64,
        alarm: Option<Tick>,
        takes: u64,
    ) -> Sleeping {
        let looks = Tick(entered.0 + least);
        Sleeping {
            deep,
            entered,
            reached: entered,
            looks: Some(looks),
            alarm: alarm.filter(|&at| at > looks),
            takes,
            woken: None,
        }
    }

    pub(crate) fn next(&self) -> Next {
        match (self.woken, self.looks.or(self.alarm)) {
            (Some((at, sources)), _) => Next::Wake(at, sources),
            (None, Some(at)) => Next::Look(at),
            (None, None) => Next::Never,
        }
    }

    /// Takes the wake sources `up` at `at`, as the look [`Sleeping::next`] gave or a pad's net
    /// moves, which have the chip run again at `runs`. Before the first look nothing wakes it.
    pub(crate) fn look(&mut self, at: Tick, up: u32, runs: Tick) {
        if self.woken.is_some() || self.looks.is_some_and(|looks| at < looks) {
            return;
        }
        if up != 0 {
            self.woken = Some((runs, up));
        } else if self.looks.take().is_none() && self.alarm.is_some_and(|alarm| alarm <= at) {
            self.alarm = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_source_up_after_the_shortest_sleep_wakes_it() {
        let asleep = Sleeping::new(true, Tick(100), 10, Some(Tick(500)), 7);
        assert_eq!(asleep.next(), Next::Look(Tick(110)));
        let mut pad = asleep;
        pad.look(Tick(105), 1, Tick(112));
        assert_eq!(pad.next(), Next::Look(Tick(110)), "too early");
        pad.look(Tick(110), 0, Tick(117));
        assert_eq!(pad.next(), Next::Look(Tick(500)));
        pad.look(Tick(300), 1, Tick(307));
        pad.look(Tick(303), 2, Tick(310));
        assert_eq!(pad.next(), Next::Wake(Tick(307), 1));
        let mut timer = asleep;
        timer.look(Tick(110), 0, Tick(117));
        timer.look(Tick(500), 8, Tick(507));
        assert_eq!(timer.next(), Next::Wake(Tick(507), 8));
        let mut never = Sleeping::new(false, Tick(0), 1, None, 7);
        never.look(Tick(1), 0, Tick(8));
        assert_eq!(never.next(), Next::Never);
    }
}
