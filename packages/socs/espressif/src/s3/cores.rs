//! The two cores and the order they run in.
//!
//! The next step to run is the one with the lowest start cycle, and the PRO CPU's at a tie. A
//! core's key is its cycle while it may run, or its wake while it is parked. A core that may not
//! run has no key: an APP CPU never reset, one that `SYSTEM_CORE_1_CONTROL_0_REG` or the RTC
//! stall holds, and a halted core. Each slice runs one core up to the other's key, so a run to
//! any limit runs a prefix of that one order, and a run split at any cycles runs the same steps.
//!
//! A store that changes what a core may do sets a [`Steer`]. The storing core returns before
//! its next step, and the steer moves the other core before either runs on.
//!
//! A core that the bus stopped in a step to list an access runs its next step before the other
//! core runs any, whatever their cycles. That step is the stopped one again, unless an interrupt
//! falls due on its cycle, which the core then takes first. A refetch can have charged the
//! stopped step a cycle past the other core's key, and the other core's step would otherwise
//! land between the stop and its rerun. A core that the stopped step's own store holds keeps no
//! such turn. A stop at a fetch charges no cycle, so the order runs that core next already, and
//! a watchdog stage that falls due first runs out first. A stopped step charged onto the run's
//! limit keeps its turn into the next run, so a watchdog stage due on that cycle runs out
//! before it, as on one core.
//!
//! A core in `WAITI` parks until its wake, the first cycle at which a poll can latch what no
//! access changed. Each slice of the other core then runs up to that wake, not one step. A store
//! to a peripheral register other than a quiet SYSTIMER snapshot, a steer of the APP CPU, and
//! each return from a run put a parked core where it would stand had it polled after each step
//! of the other, so it runs every poll that can see a change at the cycle it would have run it. So no core is parked between runs,
//! and an input from the seam never meets one. A core in `WAITI` polls on the first cycle after
//! the input's tick, where a core that polled at each run's limit would read it. A change that
//! keeps a core parked across runs must rouse it at an input, with a test that pins its cycle.
//!
//! On a chip that follows its draw, each core stops where it enters `WAITI` and where it takes
//! the interrupt that ends one, so the run sees each change of how many cores run at its cycle.
//! The chip draws by a new count once it has held for [`SETTLE`], at that tick, which
//! [`Cores::settle`] gives [`Soc::redraw`]. A count that holds for less, such as an interrupt
//! that wakes an idle core for a few microseconds, leaves the draw as it was.
//!
//! A core that stops at a slice's limit inside a spin on one SRAM word, which it found as a
//! [`RamSpin`], parks the same way until the spin's wake. So the other core no longer runs a
//! step at a time while one waits on a flag, as during a flash write. Besides what rouses a
//! core in `WAITI`, a store to that word and a store that moves the code version rouse it, and
//! the storing core returns before its next step. Roused at a cycle, it stands on the first op
//! of its spin that starts there or after, as if it had run each pass.
//!
//! `CCOUNT` counts through a hold while the APP CPU's clock runs, and not while
//! `CLKGATE_EN` gates it. A reset sets it to 0.
//!
//! A store that makes an unstarted APP CPU runnable leaves it unstarted and records the cycle.
//! The run ends if a later store to `SYSTEM_CORE_1_CONTROL_0_REG` does not set `RESETING`, or if
//! [`APP_RESET_BOUND`] PRO CPU cycles pass with no reset. The bound is the model's, not a chip
//! figure. A jump to itself while that release is pending ends at the bound, not as a halt.

use orbe_xtensa::{Core, Cycle, Decodes, RamSpin, Sr, Stop};

use super::Refused;
use super::app::Steer;
use super::clock::{TICK_HZ, Tick};
use super::soc::{CoreBus, Ending, Soc, Step};

/// Which of the S3's two CPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CoreId {
    Pro,
    App,
}

impl CoreId {
    /// What the CPU's core holds at reset: the mask ROM's reset vector and vector base, and its
    /// `PRID`, `0xCDCD` on the PRO CPU and `0xABAB` on the APP CPU. IDF v5.5.5,
    /// `components/xtensa/include/xtensa_context.h`.
    pub(crate) const fn reset(self) -> orbe_xtensa::Reset {
        orbe_xtensa::Reset {
            pc: 0x4000_0400,
            vecbase: 0x4000_0000,
            prid: match self {
                CoreId::Pro => 0xcdcd,
                CoreId::App => 0xabab,
            },
        }
    }
}

/// PRO CPU cycles an unstarted APP CPU may stay runnable before the run ends.
const APP_RESET_BOUND: u64 = 1_000;

type Xtensa = Core<orbe_xtensa::Esp32s3>;

#[derive(Clone, Debug)]
struct Lane {
    core: Xtensa,
    run: Run,
}

/// Where a core stands in the order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    /// Runs from its cycle.
    Ready,
    /// In `WAITI`, with no poll before `wake` that can latch what no access changed.
    Parked { wake: Cycle },
    /// In a spin on one SRAM word, with no poll before the spin's wake that can latch what no
    /// access changed.
    Spinning(RamSpin),
    /// At a jump to itself that only an NMI leaves, with no source routed to its NMI line.
    Halted,
}

impl Lane {
    /// Unparks a parked core at `at`. A spinning core moves on to its first step at or after
    /// `at`, where it would stand had it spun there.
    fn rouse(&mut self, at: Cycle) {
        match self.run {
            Run::Parked { wake } => {
                debug_assert!(at <= wake, "roused at {at:?} past its wake {wake:?}");
                self.core.skip_to(at);
                self.run = Run::Ready;
            }
            Run::Spinning(spin) => {
                debug_assert!(at <= spin.wake(), "roused at {at:?} past its wake");
                self.core.leave_spin(&spin, at);
                self.run = Run::Ready;
            }
            Run::Ready | Run::Halted => {}
        }
    }
}

/// The APP CPU. The model knows no state of it before its first reset.
#[derive(Clone, Debug)]
enum App {
    /// Never started. `released` is the cycle a store made it runnable with no reset yet.
    Unstarted {
        released: Option<Cycle>,
    },
    Started(Box<Lane>),
}

/// How long a new count of running cores holds before the chip draws by it, 100 us in ticks.
/// The datasheet's current tables give steady states, so a core's few microseconds in an
/// interrupt between waits is left out of its draw, and the run does not stop for it.
pub(crate) const SETTLE: u64 = TICK_HZ / 10_000;

#[derive(Clone, Debug)]
pub(crate) struct Cores {
    pro: Lane,
    app: App,
    /// The cycle through which every core has run everything, apart from the other core's steps
    /// that a stopped core's turn holds back.
    reached: Cycle,
    /// The core the bus stopped to list an access, which runs its next step before the other
    /// core runs, while it may run.
    rerun: Option<CoreId>,
    /// How many cores the chip draws for, as [`Cores::running`] gave it once it held for
    /// [`SETTLE`].
    running: u8,
    /// A new count of running cores and the tick it started at, until it has held for
    /// [`SETTLE`] or the count goes back.
    pending: Option<(u8, Tick)>,
    /// Whether each core stops where its `WAITI` starts and ends, so the run follows `running`.
    waits: bool,
    /// How many more slices a test lets the cores run before it fails, so that a test whose run
    /// stops moving fails rather than hangs.
    #[cfg(test)]
    pub(crate) slices_left: u64,
}

impl Cores {
    /// The PRO CPU as `pro`, and the APP CPU not started.
    pub(crate) fn new(pro: Xtensa) -> Cores {
        let running = u8::from(!pro.waiting());
        Cores {
            reached: pro.cycle(),
            pro: Lane {
                core: pro,
                run: Run::Ready,
            },
            app: App::Unstarted { released: None },
            rerun: None,
            running,
            pending: None,
            waits: false,
            #[cfg(test)]
            slices_left: 1_000_000,
        }
    }

    pub(crate) fn reached(&self) -> Cycle {
        self.reached
    }

    /// Each core's decode table, the PRO CPU's first, which leaves them none.
    pub(crate) fn take_decodes(&mut self) -> [Decodes; 2] {
        [CoreId::Pro, CoreId::App].map(|id| {
            self.lane_mut(id)
                .map_or_else(Decodes::default, |lane| lane.core.take_decodes())
        })
    }

    /// Gives each started core back the table [`Cores::take_decodes`] took from that core, on
    /// code the same as the code it was built on.
    pub(crate) fn put_decodes(&mut self, decodes: [Decodes; 2]) {
        for (id, decodes) in [CoreId::Pro, CoreId::App].into_iter().zip(decodes) {
            if let Some(lane) = self.lane_mut(id) {
                lane.core.put_decodes(decodes);
            }
        }
    }

    /// The core `id`, which has started.
    pub(crate) fn core(&self, id: CoreId) -> &Xtensa {
        &self.lane(id).expect("a started core").core
    }

    fn lane(&self, id: CoreId) -> Option<&Lane> {
        match (id, &self.app) {
            (CoreId::Pro, _) => Some(&self.pro),
            (CoreId::App, App::Started(lane)) => Some(lane),
            (CoreId::App, App::Unstarted { .. }) => None,
        }
    }

    fn lane_mut(&mut self, id: CoreId) -> Option<&mut Lane> {
        match (id, &mut self.app) {
            (CoreId::Pro, _) => Some(&mut self.pro),
            (CoreId::App, App::Started(lane)) => Some(lane),
            (CoreId::App, App::Unstarted { .. }) => None,
        }
    }

    /// The cycle a store made the unstarted APP CPU runnable, when one has.
    fn app_released(&self) -> Option<Cycle> {
        match self.app {
            App::Unstarted { released } => released,
            App::Started(_) => None,
        }
    }

    /// Ends the run at the reset bound. The PRO CPU stands at that cycle, on the instruction it
    /// had reached.
    fn refuse_unreset(&mut self, soc: &mut Soc) {
        let at = self.app_released().expect("a release");
        self.pro.core.skip_to(Cycle(at.0 + APP_RESET_BOUND));
        let refused = Refused::Register("SYSTEM", "app_cpu_without_reset");
        soc.ending = Some(Ending::Refused(refused));
    }

    /// The start of `id`'s next step, or its wake while parked, while it may run.
    fn key(&self, id: CoreId, soc: &Soc) -> Option<Cycle> {
        let lane = self.lane(id)?;
        if id == CoreId::App && !soc.app_runs() {
            return None;
        }
        match lane.run {
            Run::Ready => Some(lane.core.cycle()),
            Run::Parked { wake } => Some(wake),
            Run::Spinning(spin) => Some(spin.wake()),
            Run::Halted => None,
        }
    }

    fn rouse(&mut self, at: Cycle) {
        for id in [CoreId::Pro, CoreId::App] {
            if let Some(lane) = self.lane_mut(id) {
                lane.rouse(at);
            }
        }
    }

    /// Whether a core is parked.
    pub(crate) fn parked(&self) -> bool {
        [CoreId::Pro, CoreId::App]
            .into_iter()
            .filter_map(|id| self.lane(id))
            .any(|lane| matches!(lane.run, Run::Parked { .. } | Run::Spinning(_)))
    }

    /// How many cores run instructions: the PRO CPU and a started APP CPU that its stall bits
    /// let run, each while it is not in `WAITI`. A core at a jump to itself runs it. Table 5-9
    /// of the ESP32-S3 Series Datasheet v2.2 gives the other core of its one-core rows as idle,
    /// so an APP CPU that never started or is held counts as idle.
    pub(crate) fn running(&self, soc: &Soc) -> u8 {
        let app = match &self.app {
            App::Started(lane) => soc.app_runs() && !lane.core.waiting(),
            App::Unstarted { .. } => false,
        };
        u8::from(!self.pro.core.waiting()) + u8::from(app)
    }

    /// Each core, and the APP CPU once it starts, stops where its `WAITI` starts and ends, so
    /// the run follows how many cores run.
    pub(crate) fn follow_waits(&mut self, soc: &Soc) {
        self.waits = true;
        self.recounted(soc);
        for id in [CoreId::Pro, CoreId::App] {
            if let Some(lane) = self.lane_mut(id) {
                lane.core.stop_at_waits();
            }
        }
    }

    /// How many cores the chip draws for.
    pub(crate) fn counted(&self) -> u8 {
        self.running
    }

    /// Draws for the cores that run now, with nothing pending, as after a wake from sleep.
    pub(crate) fn recounted(&mut self, soc: &Soc) {
        self.running = self.running(soc);
        self.pending = None;
    }

    /// The tick a pending count of running cores has held for [`SETTLE`] by.
    pub(crate) fn settles(&self) -> Option<Tick> {
        self.pending.map(|(_, since)| Tick(since.0 + SETTLE))
    }

    /// Draws for a pending count that has held for [`SETTLE`] by `now`, from the tick it did,
    /// which [`Soc::redraw`] takes.
    pub(crate) fn settle(&mut self, now: Tick, soc: &mut Soc) {
        if let Some(at) = self.settles()
            && at <= now
        {
            self.running = self.pending.take().expect("a pending count").0;
            soc.redraw(at);
        }
    }

    /// After `id`'s step, which may have changed how many cores run: a new count is pending
    /// from that step's tick, and a count back at the one the chip draws for is no longer.
    fn recount(&mut self, id: CoreId, soc: &mut Soc) {
        if !self.waits {
            return;
        }
        let cycle = self.lane(id).expect("a core that ran").core.cycle();
        let now = soc.clock.tick(cycle);
        self.settle(now, soc);
        let running = self.running(soc);
        self.pending = match self.pending {
            _ if running == self.running => None,
            Some((count, since)) if count == running => Some((count, since)),
            _ => Some((running, now)),
        };
    }

    /// Sets `reached` to the lowest key, or to `until` when no core may run.
    fn reach(&mut self, soc: &Soc, until: Cycle) {
        let keys = [self.key(CoreId::Pro, soc), self.key(CoreId::App, soc)];
        self.reached = keys.into_iter().flatten().min().unwrap_or(until);
    }

    /// Runs the cores in order until every key reaches `until`, or a core stops for another
    /// reason, and returns that core and its stop. With no core that may run, the PRO CPU
    /// stops with [`Stop::Spin`] at the latest cycle any core ran to, and `reached` is `until`.
    ///
    /// The slice forgets the peripherals' events as it starts and again as it ends. A run
    /// split inside a slice starts another one, which asks every peripheral, so what a slice
    /// kept depends on where the run split. No later slice reads it, so the chip forgets it
    /// and holds the same state however its run split.
    pub(crate) fn run_until(&mut self, soc: &mut Soc, until: Cycle) -> (CoreId, Stop) {
        soc.forget_events();
        let stop = self.run_slice(soc, until);
        soc.forget_events();
        stop
    }

    /// [`Cores::run_until`] between its two forgets.
    fn run_slice(&mut self, soc: &mut Soc, until: Cycle) -> (CoreId, Stop) {
        loop {
            if self
                .app_released()
                .is_some_and(|at| self.pro.core.cycle() >= Cycle(at.0 + APP_RESET_BOUND))
            {
                self.refuse_unreset(soc);
                self.reach(soc, until);
                return (CoreId::Pro, Stop::Bus);
            }
            let keys = [self.key(CoreId::Pro, soc), self.key(CoreId::App, soc)];
            let rerun = self
                .rerun
                .take()
                .and_then(|id| keys[id as usize].map(|key| (id, key)));
            let pick = match (rerun, keys) {
                (Some((stopped, _)), _) => stopped,
                (None, [Some(pro), Some(app)]) if app < pro => CoreId::App,
                (None, [None, Some(_)]) => CoreId::App,
                (None, [Some(_), _]) => CoreId::Pro,
                (None, [None, None]) => {
                    if let Some(app) = self.lane(CoreId::App).map(|lane| lane.core.cycle()) {
                        self.pro.core.skip_to(app);
                    }
                    self.reached = until;
                    return (CoreId::Pro, Stop::Spin);
                }
            };
            let other = keys[1 - pick as usize];
            let mut limit = if let Some((stopped, key)) = rerun {
                if key >= until {
                    self.rerun = Some(stopped);
                    self.reached = until;
                    return (stopped, Stop::Limit);
                }
                Cycle(key.0 + 1)
            } else {
                let reached = keys.into_iter().flatten().min().expect("a key");
                if reached >= until {
                    self.rouse(until);
                    self.reach(soc, until);
                    return (pick, Stop::Limit);
                }
                other.map_or(until, |key| {
                    until.min(Cycle(key.0 + u64::from(pick == CoreId::Pro)))
                })
            };
            if pick == CoreId::Pro
                && let Some(at) = self.app_released()
            {
                limit = limit.min(Cycle(at.0 + APP_RESET_BOUND));
            }
            let watched = match self.lane(other_core(pick)).map(|lane| lane.run) {
                Some(Run::Spinning(spin)) => {
                    Some(Soc::sram_word(spin.word()).expect("a spin watches SRAM"))
                }
                _ => None,
            };
            let step = Step {
                core: pick,
                start: Cycle(0),
                paired: matches!(self.app, App::Started(_)),
                app_released: self.app_released(),
                other_sleeps: self
                    .lane(other_core(pick))
                    .is_some_and(|lane| lane.run != Run::Ready),
                watched,
            };
            #[cfg(test)]
            {
                self.slices_left = self.slices_left.checked_sub(1).expect("a slice left");
            }
            let key = keys[pick as usize].expect("a key");
            let lane = self.lane_mut(pick).expect("a key");
            lane.rouse(key);
            let mut bus = CoreBus::new(soc, step);
            let stop = lane.core.run_until(&mut bus, limit);
            let start = bus.last_start();
            let steered = soc.steer.take().map(|steer| self.apply(pick, steer, soc));
            if steered.is_some() || stop == Stop::Wait {
                self.recount(pick, soc);
            }
            if soc.sleep_request.is_some() {
                let other = other_core(pick);
                if let Some(lane) = self.lane_mut(other) {
                    lane.rouse(Cycle(start.0 + bias(other)));
                }
                self.reach(soc, until);
                return (pick, stop);
            }
            match stop {
                Stop::Limit => {
                    let lane = self.lane_mut(pick).expect("a key");
                    if let Some(wake) = lane.core.wake() {
                        lane.run = Run::Parked { wake };
                    } else if let Some(spin) = lane.core.ram_spin() {
                        lane.run = Run::Spinning(spin);
                    }
                }
                Stop::Yield | Stop::Wait => {}
                Stop::Spin if self.key(other_core(pick), soc).is_some() => {
                    if !soc.routes_to_nmi(pick) {
                        self.lane_mut(pick).expect("a key").run = Run::Halted;
                    }
                }
                Stop::Spin if self.app_released().is_some() => {
                    self.refuse_unreset(soc);
                    self.reach(soc, until);
                    return (CoreId::Pro, Stop::Bus);
                }
                stop => {
                    if stop == Stop::Bus && (soc.first_touch.is_some() || soc.change_stop) {
                        self.rerun = Some(pick);
                    }
                    let other = other_core(pick);
                    if let Some(lane) = self.lane_mut(other) {
                        lane.rouse(Cycle(start.0 + bias(other)));
                    }
                    self.reach(soc, until);
                    return (pick, stop);
                }
            }
        }
    }

    /// Applies the steer a store by `storer` set.
    fn apply(&mut self, storer: CoreId, steer: Steer, soc: &Soc) {
        match steer {
            Steer::Reset(at) => {
                let mut core = Core::reset(CoreId::App.reset(), at);
                if self.waits {
                    core.stop_at_waits();
                }
                self.app = App::Started(Box::new(Lane {
                    core,
                    run: Run::Ready,
                }));
            }
            Steer::Run { at, clocked } => match &mut self.app {
                App::Started(lane) => {
                    lane.rouse(at);
                    let ccount = lane.core.special(Sr::Ccount);
                    lane.core.skip_to(at);
                    if !clocked {
                        lane.core.set_special(Sr::Ccount, ccount);
                    }
                }
                App::Unstarted { released } if released.is_none() && soc.app_runs() => {
                    *released = Some(at);
                }
                App::Unstarted { .. } => {}
            },
            Steer::Wake(at) => {
                let other = other_core(storer);
                let nmi = soc.routes_to_nmi(other);
                let Some(lane) = self.lane_mut(other) else {
                    return;
                };
                match lane.run {
                    Run::Parked { .. } | Run::Spinning(_) => lane.rouse(Cycle(at.0 + bias(other))),
                    Run::Halted if nmi => {
                        lane.core.skip_to(at);
                        lane.run = Run::Ready;
                    }
                    Run::Ready | Run::Halted => {}
                }
            }
        }
    }
}

/// How far past the start of the other core's step `id` would stand had it polled after that
/// step. The PRO CPU runs first on a tie, so it stands a cycle on.
fn bias(id: CoreId) -> u64 {
    u64::from(id == CoreId::Pro)
}

fn other_core(id: CoreId) -> CoreId {
    match id {
        CoreId::Pro => CoreId::App,
        CoreId::App => CoreId::Pro,
    }
}
