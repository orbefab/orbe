//! The two cores and the order they run in, which is the S3's order.
//!
//! The next step to run is the one with the lowest start cycle, and the PRO CPU's at a tie. A
//! core's key is its cycle while it may run, or its wake while it is parked. A core that is held
//! or halted has no key. Each slice runs one core up to the other's key, so a run to any limit
//! runs a prefix of that one order, and a run split at any cycles runs the same steps.
//!
//! While both cores are busy, [`crate::ahead`] runs them ahead of each other with the result of
//! that order, and the slices run the steps it leaves.
//!
//! A core in `WAITI`, or in a spin on one SRAM word, parks until the first cycle at which a poll
//! can latch what no access changed. A store by the other core that may change what it would see,
//! or an access that reaches that cycle in a step that starts before it, puts it back where it
//! would stand had it polled after each of the other's steps.
//!
//! Unlike on the S3, either core can hold or reset the other, since a restart from the APP CPU
//! resets and stalls the PRO CPU. Both cores exist from power-on, with the APP CPU held. `CCOUNT`
//! counts through a hold.
//!
//! IDF's panic handler stalls the other CPU before it prints, so a stall of one core by the other
//! is where the run looks for a crash, as [`crash_sign`] says.
//!
//! On a chip that follows its draw, each core stops where it enters `WAITI` and where it takes the
//! interrupt that ends one, so the run sees each change of how many cores run at its cycle.

use orbe_xtensa::{Core, Cycle, Decodes, RamSpin, Sr, Stop};

use super::soc::{CoreBus, Soc, Step};
use crate::ahead::{Ahead, spinning};
use crate::host::{crash_sign, panicked};
use crate::running::Running;
use crate::s3::{CoreId, Crash, CrashKind, Tick};

type Xtensa = Core<orbe_xtensa::Esp32>;

const BOTH: [CoreId; 2] = [CoreId::Pro, CoreId::App];

#[derive(Clone, Debug)]
struct Lane {
    core: Xtensa,
    run: Run,
    /// Whether something held it when its hold last changed.
    held: bool,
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
    /// At a jump to itself with every interrupt masked. Only a reset takes it out, since no
    /// source may route to the NMI line.
    Halted,
}

impl Lane {
    fn new(id: CoreId, held: bool) -> Lane {
        Lane {
            core: Core::new(id.reset()),
            run: Run::Ready,
            held,
        }
    }

    /// Whether the core takes FreeRTOS's tick, the timer interrupt of `CCOMPARE0`. The ROM and the
    /// bootloader leave it off. IDF v5.5.5,
    /// `components/freertos/FreeRTOS-Kernel/portable/xtensa/include/freertos/xtensa_timer.h`.
    fn ticks(&self) -> bool {
        self.core.special(Sr::IntEnable) & 1 << 6 != 0
    }

    /// Unparks a parked core at `at`.
    fn rouse(&mut self, at: Cycle) {
        match self.run {
            Run::Parked { .. } => self.core.skip_to(at),
            Run::Spinning(spin) => self.core.leave_spin(&spin, at),
            Run::Ready | Run::Halted => return,
        }
        self.run = Run::Ready;
    }

    /// The start of its next step, or its wake while parked, while it may run.
    fn key(&self) -> Option<Cycle> {
        if self.held {
            return None;
        }
        match self.run {
            Run::Ready => Some(self.core.cycle()),
            Run::Parked { wake } => Some(wake),
            Run::Spinning(spin) => Some(spin.wake()),
            Run::Halted => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Cores {
    lanes: [Lane; 2],
    /// The cycle through which every core has run everything.
    reached: Cycle,
    /// The tick of the last reset of a core on which FreeRTOS ran its tick.
    ticked: Option<Tick>,
    /// The tick the PRO CPU last started over at.
    booted: Tick,
    /// A crash the run has not taken.
    pub(crate) crash: Option<Crash>,
    /// The [`Soc::starts`] of the last crash. A panic that itself faults, and the restart after a
    /// panic, stall or reset the other core again before the next program starts.
    crashed: Option<u32>,
    /// How many cores the chip draws for.
    running: Running,
    /// Whether each core stops where its `WAITI` starts and ends, so the run follows `running`.
    waits: bool,
    pub(crate) ahead: Ahead,
}

/// Why [`Cores::run_until`] returned before its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Early {
    /// A store changed something the run follows. The cores stand after that step.
    Asked,
    /// This core stopped before the instruction at its PC.
    Stopped(CoreId, Stop),
}

impl Cores {
    /// Both cores at power-on.
    pub(crate) fn new(soc: &Soc) -> Cores {
        Cores {
            lanes: BOTH.map(|id| Lane::new(id, soc.held(id))),
            reached: Cycle(0),
            ticked: None,
            booted: Tick(0),
            crash: None,
            crashed: None,
            running: Running::new(1),
            waits: false,
            ahead: Ahead::default(),
        }
    }

    /// How many cores run instructions, each while nothing holds it and it is not in `WAITI`. A
    /// core at a jump to itself runs it.
    fn count(&self) -> u8 {
        let runs = |lane: &&Lane| !lane.held && !lane.core.waiting();
        self.lanes.iter().filter(runs).count() as u8
    }

    /// Has each core stop where its `WAITI` starts and ends, so the run follows how many run.
    pub(crate) fn follow_waits(&mut self) {
        self.waits = true;
        self.running = Running::new(self.count());
        for lane in &mut self.lanes {
            lane.core.stop_at_waits();
        }
    }

    /// How many cores the chip draws for, and the tick by which a new count takes its place.
    pub(crate) fn counted(&self) -> u8 {
        self.running.counted()
    }

    pub(crate) fn settles(&self) -> Option<Tick> {
        self.running.settles()
    }

    /// Draws for a new count that has held by `now`, from the tick it did, which [`Soc::redraw`]
    /// takes.
    pub(crate) fn settle(&mut self, now: Tick, soc: &mut Soc) {
        if let Some(at) = self.running.settle(now) {
            soc.redraw(at);
        }
    }

    /// Draws for the cores that run now, with nothing pending, as after a wake from sleep.
    pub(crate) fn recounted(&mut self) {
        if self.waits {
            self.running = Running::new(self.count());
        }
    }

    /// The step that ended at `cycle` may have changed how many cores run.
    fn recount(&mut self, cycle: Cycle, soc: &mut Soc) {
        if self.waits {
            let now = soc.time(cycle);
            self.settle(now, soc);
            self.running.recount(self.count(), now);
        }
    }

    pub(crate) fn reached(&self) -> Cycle {
        self.reached
    }

    /// Where each core that runs stands, its stack read with `word`.
    pub(crate) fn places(
        &self,
        word: impl Fn(u32) -> Option<u32>,
        mut saw: impl FnMut(orbe_mcu::Place),
    ) {
        for id in BOTH {
            let lane = &self.lanes[id as usize];
            if !lane.held {
                saw(crate::host::place(id, &lane.core, &word));
            }
        }
    }

    pub(crate) fn pc(&self, id: CoreId) -> u32 {
        self.lanes[id as usize].core.pc()
    }

    /// Where the last exception of `id` came from.
    pub(crate) fn raised_at(&self, id: CoreId) -> u32 {
        self.lanes[id as usize].core.special(Sr::Epc1)
    }

    /// Whether FreeRTOS has run its tick on a core, which starts just before `setup()` or
    /// `app_main`.
    pub(crate) fn os_ticks(&self) -> bool {
        self.ticked.is_some() || self.ticks()
    }

    /// Whether FreeRTOS runs its tick on a core now, which it does from just before `setup()` or
    /// `app_main` to the next reset.
    pub(crate) fn ticks(&self) -> bool {
        self.lanes.iter().any(Lane::ticks)
    }

    /// The tick the PRO CPU last started over at, 0 until something resets it.
    pub(crate) fn booted(&self) -> Tick {
        self.booted
    }

    /// Whether a reset since `boot` ended a program that ran FreeRTOS's tick.
    pub(crate) fn ran_since(&self, boot: Tick) -> bool {
        self.ticked.is_some_and(|at| at > boot)
    }

    /// Each core's decode table, the PRO CPU's first, which leaves them none.
    pub(crate) fn take_decodes(&mut self) -> [Decodes; 2] {
        self.lanes.each_mut().map(|lane| lane.core.take_decodes())
    }

    /// Gives each core back the table [`Cores::take_decodes`] took from it, on code the same as the
    /// code it was built on.
    pub(crate) fn put_decodes(&mut self, decodes: [Decodes; 2]) {
        for (lane, decodes) in self.lanes.iter_mut().zip(decodes) {
            lane.core.put_decodes(decodes);
        }
    }

    #[cfg(test)]
    pub(crate) fn core(&self, id: CoreId) -> &Xtensa {
        &self.lanes[id as usize].core
    }

    /// Starts both cores over at `at`, as a reset of the whole chip does.
    pub(crate) fn reset(&mut self, soc: &mut Soc, at: Cycle) {
        self.crash_at_restart(at, soc);
        for id in BOTH {
            self.start_over(id, at, soc);
            self.lanes[id as usize].held = soc.held(id);
        }
        self.reached = at;
        self.recount(at, soc);
    }

    fn start_over(&mut self, id: CoreId, at: Cycle, soc: &Soc) {
        let now = soc.time(at);
        let lane = &mut self.lanes[id as usize];
        if lane.ticks() {
            self.ticked = Some(now);
        }
        if id == CoreId::Pro {
            self.booted = now;
        }
        lane.core = Core::reset(id.reset(), at);
        if self.waits {
            lane.core.stop_at_waits();
        }
        lane.run = Run::Ready;
    }

    fn reach(&mut self, until: Cycle) {
        let keys = self.lanes.each_ref().map(Lane::key);
        self.reached = keys.into_iter().flatten().min().unwrap_or(until);
    }

    /// Runs the cores in order until every key reaches `until`, or a core stops early. A new count
    /// of running cores brings `until` nearer, to the cycle it settles at, so the chip draws for it
    /// before anything a core does later.
    pub(crate) fn run_until(&mut self, soc: &mut Soc, mut until: Cycle) -> Option<Early> {
        loop {
            self.run_ahead(soc, until);
            let keys = self.lanes.each_ref().map(Lane::key);
            let pick = match keys {
                [Some(pro), Some(app)] if app < pro => CoreId::App,
                [None, Some(_)] => CoreId::App,
                [Some(_), _] => CoreId::Pro,
                [None, None] => {
                    self.reached = until;
                    return None;
                }
            };
            let key = keys[pick as usize].expect("a key");
            if key >= until {
                for lane in &mut self.lanes {
                    lane.rouse(until);
                }
                self.reach(until);
                return None;
            }
            let other = other_core(pick);
            let waiting = &self.lanes[other as usize];
            let sleeps =
                !waiting.held && matches!(waiting.run, Run::Parked { .. } | Run::Spinning(_));
            let limit = keys[other as usize].map_or(until, |at| {
                // A step that reaches a parked core's wake may wake it, so it ends the slice.
                let ties = pick == CoreId::Pro && (!sleeps || key == at);
                until.min(Cycle(at.0 + u64::from(ties)))
            });
            let step = Step {
                core: pick,
                start: key,
                other_sleeps: sleeps,
                other_wakes: (waiting.key().filter(|_| sleeps)).unwrap_or(Cycle(u64::MAX)),
                watched: match waiting.run {
                    Run::Spinning(spin) => Some(spin.word() & !3),
                    _ => None,
                },
            };
            let lane = &mut self.lanes[pick as usize];
            lane.rouse(key);
            let mut bus = CoreBus::new(soc, step);
            let stop = lane.core.run_until(&mut bus, limit);
            let start = bus.start();
            let steered = std::mem::take(&mut soc.steer);
            if steered {
                self.apply(soc, pick, start);
            }
            if steered || stop == Stop::Wait {
                self.recount(self.lanes[pick as usize].core.cycle(), soc);
                if let Some(at) = self.settles() {
                    until = until.min(soc.clock.cycle_after(at));
                }
            }
            let asked = std::mem::take(&mut soc.asks);
            match stop {
                Stop::Bus | Stop::Unimplemented(_) => {
                    self.lanes[other as usize].rouse(Cycle(start.0 + bias(other)));
                    self.reach(until);
                    return Some(Early::Stopped(pick, stop));
                }
                _ if asked => {
                    self.lanes[other as usize].rouse(Cycle(start.0 + bias(other)));
                    self.reach(until);
                    return Some(Early::Asked);
                }
                Stop::Spin => self.lanes[pick as usize].run = Run::Halted,
                Stop::Limit => {
                    let lane = &mut self.lanes[pick as usize];
                    if let Some(wake) = lane.core.wake() {
                        lane.run = Run::Parked { wake };
                    } else if let Some(spin) = lane.core.ram_spin() {
                        lane.run = Run::Spinning(spin);
                    }
                }
                Stop::Yield | Stop::Wait => {}
            }
        }
    }

    /// Runs two busy cores ahead of each other, as [`crate::ahead`] says, up to a step that must
    /// run in the strict order. Every other case is left to the slices.
    fn run_ahead(&mut self, soc: &mut Soc, until: Cycle) {
        let busy = |lane: &Lane| lane.run == Run::Ready && !lane.held && !lane.core.waiting();
        if !self.lanes.iter().all(busy) {
            return;
        }
        let cores = self.lanes.each_mut().map(|lane| &mut lane.core);
        if self.ahead.run(cores, soc, until) {
            for lane in &mut self.lanes {
                if let Some(spin) = spinning(&lane.core, soc) {
                    lane.run = Run::Spinning(spin);
                }
            }
        }
    }

    /// Applies what the step by `storer` that started at `start` did to the cores: a reset, a
    /// change of a hold, and a wake of the other core.
    fn apply(&mut self, soc: &mut Soc, storer: CoreId, start: Cycle) {
        for id in BOTH {
            let reset = std::mem::take(&mut soc.core_resets[id as usize]);
            let at = if id == storer {
                self.lanes[id as usize].core.cycle()
            } else {
                Cycle(start.0 + bias(id))
            };
            let held = soc.held(id);
            if held && !self.lanes[id as usize].held && id != storer && soc.stalled(id) {
                self.look_for_crash(storer, start, soc);
            }
            if reset && id == CoreId::Pro {
                self.crash_at_restart(start, soc);
            }
            let lane = &mut self.lanes[id as usize];
            if held != lane.held {
                lane.rouse(at);
                lane.core.skip_to(at);
                lane.held = held;
            }
            if id != storer {
                lane.rouse(at);
            }
            if reset {
                self.start_over(id, at, soc);
            }
        }
    }
}

impl Cores {
    /// What the program on `core` crashed with, as [`crash_sign`] says. The panic handler takes
    /// the interrupt watchdog at level 5.
    fn crash(&self, core: CoreId, soc: &Soc) -> Option<(CrashKind, Option<u32>)> {
        let core = &self.lanes[core as usize].core;
        let interrupted = soc.interrupt_watchdog();
        let interrupted = interrupted.then(|| core.special(Sr::Epc5));
        crash_sign(soc.recorded(), core.raised(), interrupted)
    }

    /// Keeps the crash `core` handles at `at`, when it handles one, unless one was found since the
    /// program started.
    fn look_for_crash(&mut self, core: CoreId, at: Cycle, soc: &Soc) {
        if self.crashed == Some(soc.starts) {
            return;
        }
        if let Some((kind, pc)) = self.crash(core, soc) {
            self.crashed = Some(soc.starts);
            let at = soc.time(at);
            self.crash = Some(Crash { at, core, kind, pc });
        }
    }

    /// As [`Cores::look_for_crash`], where the PRO CPU starts over at `at`, for a panic that
    /// stalled no core on its way.
    fn crash_at_restart(&mut self, at: Cycle, soc: &Soc) {
        if self.crashed != Some(soc.starts) && panicked(soc.recorded()) {
            let found = BOTH
                .into_iter()
                .find_map(|core| Some((core, self.crash(core, soc)?)));
            let (core, (kind, pc)) = found.unwrap_or((CoreId::Pro, (CrashKind::Panic, None)));
            let at = soc.time(at);
            self.crash = Some(Crash { at, core, kind, pc });
            self.crashed = Some(soc.starts);
        }
    }
}

/// How far past the start of the other core's step `id` would stand had it polled after that
/// step. The PRO CPU runs first on a tie, so it stands a cycle on.
fn bias(id: CoreId) -> u64 {
    u64::from(id == CoreId::Pro)
}

pub(crate) fn other_core(id: CoreId) -> CoreId {
    match id {
        CoreId::Pro => CoreId::App,
        CoreId::App => CoreId::Pro,
    }
}
