//! The counter behind each watchdog: four stages, each with a hold and an action.
//!
//! A running watchdog counts each stage's hold in turn from stage 0, and after stage 3 stage 0
//! again. A feed, or a write that starts it, counts stage 0 again. A hold written below the
//! count runs out at the write. A stage that resets the chip stays run out until
//! [`super::Esp32::run_until`] acts on it, which is at the first step that starts after it. A
//! watchdog the reset leaves on then counts its next stage.
//!
//! ESP32 TRM v5.5, chapter 19, Watchdog Timers.

use super::rtc::ResetCause;
use crate::s3::Tick;

/// What a stage does when its hold runs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Nothing,
    Interrupt,
    Reset(ResetCause),
}

#[derive(Clone, Debug)]
pub(crate) struct Watchdog {
    /// The actions while it runs.
    acts: Option<[Act; 4]>,
    pub(crate) holds: [u32; 4],
    /// Source clocks for each count of a hold.
    prescale: u32,
    /// Ticks for each source clock.
    clock: u64,
    stage: usize,
    /// The source clocks the stage had counted at `since`.
    spent: u64,
    since: Tick,
}

impl Watchdog {
    pub(crate) fn new(clock: u64, holds: [u32; 4]) -> Watchdog {
        Watchdog {
            acts: None,
            holds,
            prescale: 1,
            clock,
            stage: 0,
            spent: 0,
            since: Tick(0),
        }
    }

    /// Sets the actions from `now` on, or stops the watchdog.
    pub(crate) fn run(&mut self, now: Tick, acts: Option<[Act; 4]>) {
        let acts = acts.filter(|acts| acts.iter().any(|&act| act != Act::Nothing));
        if self.acts.is_none() {
            self.feed(now);
        }
        self.acts = acts;
    }

    pub(crate) fn feed(&mut self, now: Tick) {
        (self.stage, self.spent, self.since) = (0, 0, now);
    }

    /// Brings `since` to the last source clock before `now`.
    fn advance(&mut self, now: Tick) {
        let passed = now.0.saturating_sub(self.since.0) / self.clock;
        self.spent += passed;
        self.since.0 += passed * self.clock;
    }

    /// Changes the clock at `now`. The stage keeps what it has counted.
    pub(crate) fn reclock(&mut self, now: Tick, clock: u64) {
        self.advance(now);
        (self.since, self.clock) = (now, clock);
    }

    /// Leaves out `delta` ticks for which its clock stood.
    pub(crate) fn pause(&mut self, delta: u64) {
        self.since.0 += delta;
    }

    /// Changes the prescaler at `now`. The stage keeps its count.
    pub(crate) fn prescale(&mut self, now: Tick, prescale: u32) {
        self.advance(now);
        self.spent = self.spent / u64::from(self.prescale) * u64::from(prescale.max(1));
        self.prescale = prescale.max(1);
    }

    /// The ticks a whole hold of `stage` takes. A hold of 0 runs out after one count.
    fn hold(&self, stage: usize) -> u64 {
        u64::from(self.holds[stage].max(1)) * u64::from(self.prescale) * self.clock
    }

    /// When the current stage runs out.
    fn ends(&self) -> Tick {
        let left = self
            .hold(self.stage)
            .saturating_sub(self.spent * self.clock);
        Tick(self.since.0 + left)
    }

    /// Runs the stages out through `now`, up to one that resets the chip, and returns whether one
    /// of them raised the interrupt.
    pub(crate) fn settle(&mut self, now: Tick) -> bool {
        let Some(acts) = self.acts else {
            return false;
        };
        let mut raised = false;
        let mut end = self.ends();
        while end <= now && !matches!(acts[self.stage], Act::Reset(_)) {
            raised |= acts[self.stage] == Act::Interrupt;
            self.stage = (self.stage + 1) % 4;
            (self.spent, self.since) = (0, end);
            if self.stage == 0 && !acts.iter().any(|act| matches!(act, Act::Reset(_))) {
                // Whole rounds change nothing but the interrupt, which one round raises.
                let round: u64 = (0..4).map(|stage| self.hold(stage)).sum();
                let rounds = (now.0 - end.0) / round;
                raised |= rounds > 0;
                self.since.0 += rounds * round;
            }
            end = self.ends();
        }
        raised
    }

    /// Starts the next stage at `now`, to which the watchdog has settled, if the current one
    /// resets the chip and has run out. The next reset is then a count after `now` at the least.
    pub(crate) fn pass_reset(&mut self, now: Tick) {
        if self.resets_at().is_some_and(|(at, _)| at <= now) {
            (self.stage, self.spent, self.since) = ((self.stage + 1) % 4, 0, now);
        }
    }

    /// When the next stage that does `wanted` runs out, unless one before it resets the chip.
    fn next(&self, wanted: impl Fn(Act) -> bool) -> Option<(Tick, Act)> {
        let acts = self.acts?;
        let mut end = self.ends();
        let mut stage = self.stage;
        for _ in 0..4 {
            if wanted(acts[stage]) {
                return Some((end, acts[stage]));
            }
            if matches!(acts[stage], Act::Reset(_)) {
                return None;
            }
            stage = (stage + 1) % 4;
            end.0 += self.hold(stage);
        }
        None
    }

    /// When it raises its interrupt next, if nothing feeds it.
    pub(crate) fn interrupts_at(&self) -> Option<Tick> {
        self.next(|act| act == Act::Interrupt).map(|(at, _)| at)
    }

    /// When it resets the chip, if nothing feeds it, and the cause the reset has.
    pub(crate) fn resets_at(&self) -> Option<(Tick, ResetCause)> {
        match self.next(|act| matches!(act, Act::Reset(_)))? {
            (at, Act::Reset(cause)) => Some((at, cause)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESET: Act = Act::Reset(ResetCause::Timer0Watchdog);

    #[test]
    fn stages_run_out_in_turn_until_a_feed() {
        let mut dog = Watchdog::new(6, [10, 20, 0, 0]);
        dog.prescale(Tick(0), 2);
        dog.run(
            Tick(100),
            Some([Act::Interrupt, RESET, Act::Nothing, Act::Nothing]),
        );
        assert_eq!(dog.interrupts_at(), Some(Tick(220)));
        let reset = Some((Tick(460), ResetCause::Timer0Watchdog));
        assert_eq!(dog.resets_at(), reset);
        assert!(!dog.settle(Tick(219)));
        assert!(dog.settle(Tick(220)));
        assert!(!dog.settle(Tick(9_000)), "it raises once");
        assert_eq!(dog.resets_at(), reset, "and waits run out");
        dog.feed(Tick(400));
        assert_eq!(dog.interrupts_at(), Some(Tick(520)));
        dog.run(Tick(410), None);
        assert_eq!(dog.resets_at(), None);
    }

    #[test]
    fn it_keeps_its_count_when_its_clock_changes() {
        let mut dog = Watchdog::new(12, [100, 0, 0, 0]);
        let mut acts = [Act::Nothing; 4];
        acts[0] = RESET;
        dog.run(Tick(0), Some(acts));
        dog.reclock(Tick(600), 6);
        assert_eq!(dog.resets_at().unwrap().0, Tick(900));
        dog.holds[0] = 10;
        assert_eq!(dog.resets_at().unwrap().0, Tick(600), "already run out");
    }

    #[test]
    fn rounds_with_no_reset_are_one_step() {
        let mut dog = Watchdog::new(6, [1, 1, 1, 1]);
        let mut acts = [Act::Nothing; 4];
        acts[2] = Act::Interrupt;
        dog.run(Tick(0), Some(acts));
        assert!(dog.settle(Tick(1 << 50)));
        assert!(dog.interrupts_at().unwrap() > Tick(1 << 50));
    }
}
