//! The motor-control PWM, MCPWM0 and MCPWM1: the prescalers, the three PWM timers counting up,
//! the three operators' compare values and generators, and their outputs on the GPIO matrix, as
//! ESP-IDF's legacy `driver/mcpwm.h` drives them for ESP32Servo. On the ESP32-S3, ESP32Servo
//! 6.0.0 puts each servo on a free generator of this block, and on LEDC once none is free.
//!
//! A unit's `PWM_clk` is `CRYPTO_PWM_CLK` over `MCPWM_CLK_PRESCALE + 1`, and a timer's `PT_clk`
//! is `PWM_clk` over `MCPWM_TIMERx_PRESCALE + 1` (TRM v1.8, Registers 36.1 and 36.2).
//! `CRYPTO_PWM_CLK` is 160 MHz while the CPU runs from the PLL, and the CPU's clock while it runs
//! from the crystal (TRM 7.2-5). The timer's prescaler takes effect when the timer starts (TRM
//! 36.3.2.3). A store that sets `MCPWM_TIMERx_START` to 2, run on, with `MCPWM_TIMERx_MOD` 1,
//! count up, starts a timer at its count of 0. It then counts `PT_clk` from 0 to
//! `MCPWM_TIMERx_PERIOD` and back to 0, a period of that field plus 1 cycles (TRM 36.3.2.2). Its
//! timing events are TEZ at 0 and TEP at the period, and an operator's TEA and TEB where the count
//! equals its time stamps A and B. A time stamp above the period makes no event.
//!
//! The period, the time stamps and the generator actions are shadowed (TRM 36.3.2.3 and
//! 36.3.3.1). A write reaches the active register at once when its update method is 0, and
//! otherwise at the first TEZ, or TEP for an operator's registers, that its method names. A
//! `MCPWM_GLOBAL_FORCE_UP` or `MCPWM_OPn_FORCE_UP` toggle moves them at the store. The TRM does
//! not say whether the events of the tick an update lands at compare the old values or the new.
//! The model compares the new, since an update at TEZ exists to start a period with new values.
//! An operator follows the timer `MCPWM_OPERATOR_TIMERSEL_REG` names from the store that names it.
//!
//! Each generator acts on its events with the actions of `MCPWM_GENx_A_REG` and
//! `MCPWM_GENx_B_REG`: set low, set high or nothing. When several events of a generator fall on
//! one count, the event with the highest priority whose action does something wins, in the order
//! of TRM Table 36.3-3: TEP, then TEB, then TEA, then TEZ. An event whose action is nothing does
//! not hide a lower one. IDF's `MCPWM_DUTY_MODE_0` sets PWMxA high at TEZ, low at TEA and nothing
//! at TEB, and ESP32Servo leaves B at 0. If the nothing at TEB hid the high at TEZ, PWMxA would
//! stay low, and ESP32Servo drives a servo on the board. The dead-time generator, the carrier and
//! the fault handler are bypassed, so PWMxA and PWMxB are the generator outputs. Unit u's
//! operator n sends PWMnA on GPIO matrix output `PWMu_OUTnA_IDX` and PWMnB on the next, from
//! IDF's `soc/esp32s3/include/soc/gpio_sig_map.h`. Every output is low at power-on.
//!
//! These end the run with `chip.unsupported_setting`, naming the unit: a timer that counts down
//! or up and down, a timer stopped or frozen while it counts, a start and stop command, a
//! counting timer at a period of 0, an immediate period change of a counting timer, a change to
//! the group prescaler `MCPWM_CLK_PRESCALE` while a timer of the unit counts, a timer's
//! synchronisation input or software sync, an update method on sync or one that holds the
//! update, toggle actions and actions on the `event_t0` and `event_t1` triggers, software-forced
//! outputs, the dead-time generator, the carrier, the fault handler, fault detection, capture,
//! any interrupt enable and a cleared shadow-update enable. A change to a timer's own
//! `MCPWM_TIMERx_PRESCALE` while it counts is kept and does not end the run, since the timer
//! took its prescaler when it started. `MCPWM_TIMERx_STATUS_REG`, `MCPWM_INT_RAW_REG` and
//! `MCPWM_INT_ST_REG` are not kept. The registers come from IDF's
//! `soc/esp32s3/register/soc/mcpwm_reg.h`, with the reset values TRM v1.8's Registers 36.1 to
//! 36.74 give.

use super::clock::Tick;
use super::soc::Edge;

pub(crate) const UNITS: usize = 2;
const TIMERS: usize = 3;
const OPERATORS: usize = 3;
const GENERATORS: usize = 2 * OPERATORS;

/// `PWM0_OUT0A_IDX` and `PWM1_OUT0A_IDX`. Operator n's PWMnA is this plus 2n, its PWMnB plus
/// 2n + 1.
pub(crate) const SIGNALS: [u16; UNITS] = [160, 166];

const CLK_CFG: u32 = 0x00;
const TIMER_BASE: u32 = 0x04;
const TIMER: u32 = 0x10;
const TIMER_CFG0: u32 = 0x0;
const TIMER_CFG1: u32 = 0x4;
const TIMER_SYNC: u32 = 0x8;
const TIMER_STATUS: u32 = 0xc;
const TIMER_SYNCI_CFG: u32 = 0x34;
const OPERATOR_TIMERSEL: u32 = 0x38;
const OPERATOR_BASE: u32 = 0x3c;
const OPERATOR: u32 = 0x38;
const GEN_STMP_CFG: u32 = 0x00;
const GEN_TSTMP_A: u32 = 0x04;
const GEN_TSTMP_B: u32 = 0x08;
const GEN_CFG0: u32 = 0x0c;
const GEN_FORCE: u32 = 0x10;
const GEN_A: u32 = 0x14;
const GEN_B: u32 = 0x18;
const DT_CFG: u32 = 0x1c;
const CARRIER_CFG: u32 = 0x28;
const FH_CFG0: u32 = 0x2c;
const FH_CFG1: u32 = 0x30;
const FH_STATUS: u32 = 0x34;
const FAULT_DETECT: u32 = 0xe4;
const CAP_TIMER_CFG: u32 = 0xe8;
const CAP_CH_CFG: u32 = 0xf0;
const CAP_CH: u32 = 0xfc;
const CAP_STATUS: u32 = 0x108;
const UPDATE_CFG: u32 = 0x10c;
/// `MCPWM_INT_ENA_REG`, whose every bit is refused, since the model raises no MCPWM interrupt.
pub(crate) const INT_ENA: u32 = 0x110;
const INT_RAW: u32 = 0x114;
const INT_ST: u32 = 0x118;
const INT_CLR: u32 = 0x11c;
const VERSION: u32 = 0x124;
const WORDS: usize = (VERSION / 4 + 1) as usize;

/// `CRYPTO_PWM_CLK` over `MCPWM_CLK_PRESCALE + 1` (Register 36.1).
const CLK_PRESCALE: u32 = 0xff;
/// `MCPWM_TIMERx_PRESCALE`, `MCPWM_TIMERx_PERIOD` and `MCPWM_TIMERx_PERIOD_UPMETHOD`
/// (Register 36.2).
const TIMER_PRESCALE: u32 = 0xff;
const PERIOD_SHIFT: u32 = 8;
const PERIOD: u32 = 0xffff;
const PERIOD_UPMETHOD_SHIFT: u32 = 24;
/// `MCPWM_TIMERx_START` and `MCPWM_TIMERx_MOD` (Register 36.3).
const START: u32 = 0x7;
const MOD_SHIFT: u32 = 3;
/// `MCPWM_TIMERx_SYNCI_EN` and `MCPWM_TIMERx_SYNC_SW` (Register 36.4).
const SYNCI_EN: u32 = 1 << 0;
const SYNC_SW: u32 = 1 << 1;
/// An update method's bits (Registers 36.16 and 36.19).
const ON_TEZ: u32 = 1 << 0;
const ON_TEP: u32 = 1 << 1;
const ON_SYNC: u32 = 1 << 2;
const HOLD: u32 = 1 << 3;
/// `MCPWM_GENx_A_SHDW_FULL` and `MCPWM_GENx_B_SHDW_FULL`.
const SHDW_FULL_SHIFT: u32 = 8;
/// `MCPWM_GENx_A_CNTUFORCE_MODE`, `MCPWM_GENx_B_CNTUFORCE_MODE`, `MCPWM_GENx_A_NCIFORCE` and
/// `MCPWM_GENx_B_NCIFORCE` (Register 36.20).
const CNTUFORCE: u32 = 0xf << 6;
const NCIFORCE: u32 = 1 << 10 | 1 << 13;
/// `MCPWM_GENx_A_UT0` and `MCPWM_GENx_A_UT1` (Register 36.21).
const UT01: u32 = 0xf << 8;
/// `MCPWM_DTx_DEB_MODE` to `MCPWM_DTx_B_OUTBYPASS`, bits 8 to 16 (Register 36.23): both paths
/// bypassed and nothing swapped or inverted, as at reset.
const DT_SWITCHES: u32 = 0x1ff << 8;
const DT_BYPASS: u32 = 1 << 15 | 1 << 16;
/// `MCPWM_CARRIERx_EN` (Register 36.26).
const CARRIER_EN: u32 = 1 << 0;
/// `MCPWM_FHx_SW_CBC` to `MCPWM_FHx_F0_OST` (Register 36.27).
const FH_ENABLES: u32 = 0xff;
/// `MCPWM_FHx_FORCE_CBC` and `MCPWM_FHx_FORCE_OST` (Register 36.28).
const FH_FORCE: u32 = 1 << 3 | 1 << 4;
/// `MCPWM_F0_EN` to `MCPWM_F2_EN`, and the `MCPWM_EVENT_Fn` status bits (Register 36.58).
const FAULT_EN: u32 = 0x7;
const FAULT_EVENTS: u32 = 0x7 << 6;
/// `MCPWM_CAP_TIMER_EN`, `MCPWM_CAP_SYNCI_EN` and `MCPWM_CAP_SYNC_SW` (Register 36.59).
const CAP_TIMER_ON: u32 = 1 << 0 | 1 << 1 | 1 << 5;
/// `MCPWM_CAPn_EN` and `MCPWM_CAPn_SW` (Register 36.61).
const CAP_ON: u32 = 1 << 0 | 1 << 12;
/// `MCPWM_GLOBAL_UP_EN` and `MCPWM_OPn_UP_EN`, and the force toggles beside them
/// (Register 36.68).
const UP_EN: u32 = 1 << 0 | 1 << 2 | 1 << 4 | 1 << 6;
const GLOBAL_FORCE_UP: u32 = 1 << 1;

const TIMER_CFG0_RESET: u32 = 0xff << PERIOD_SHIFT;
const GEN_FORCE_RESET: u32 = 0x20;
const DT_CFG_RESET: u32 = DT_BYPASS;
const UPDATE_CFG_RESET: u32 = 0x55;
const VERSION_RESET: u32 = 0x0210_7230;

/// A generator action (Register 36.21): 0 nothing, 1 low, 2 high, 3 toggle.
const HIGH: u32 = 2;
const TOGGLE: u32 = 3;
/// The field of each up-counting event in a generator's actions, in the priority order of TRM
/// Table 36.3-3, highest first.
const UTEP: u32 = 2;
const UTEB: u32 = 6;
const UTEA: u32 = 4;
const UTEZ: u32 = 0;

/// An operator's shadowed registers: time stamps A and B, then the actions of PWMxA and PWMxB.
const SLOT_A: usize = 0;
const SLOT_B: usize = 1;
const SLOTS: usize = 4;

/// The motor-control PWM's two units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mcpwm {
    units: [Unit; UNITS],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Unit {
    regs: [u32; WORDS],
    timers: [Timer; TIMERS],
    operators: [Operator; OPERATORS],
    /// Each generator's output, PWM0A, PWM0B, PWM1A and on.
    level: [bool; GENERATORS],
    /// The changes of an output the chip has not taken, in time order.
    edges: Vec<Edge>,
    /// Every event at or before this tick has taken effect.
    settled: Tick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timer {
    run: Option<Run>,
    /// The period's active register.
    period: u32,
    /// A period written to wait for TEZ.
    pending: Option<u32>,
}

/// A counting timer: its last TEZ, and the ticks of one `PT_clk` cycle, latched at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    tez: Tick,
    pt: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Operator {
    /// The active registers of each slot.
    active: [u32; SLOTS],
    /// The shadow of each slot that waits for its update event.
    pending: [Option<u32>; SLOTS],
}

/// What a store to the register at `offset` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Kept,
    /// Reads its reset value and keeps nothing.
    Fixed(u32),
    /// Reads 0 and keeps nothing: a status the refused parts would set, or `MCPWM_INT_CLR_REG`.
    Zero,
}

fn kind(offset: u32) -> Option<Kind> {
    Some(match offset {
        TIMER_BASE..TIMER_SYNCI_CFG if (offset - TIMER_BASE) % TIMER == TIMER_STATUS => {
            return None;
        }
        OPERATOR_BASE..FAULT_DETECT if (offset - OPERATOR_BASE) % OPERATOR == FH_STATUS => {
            Kind::Zero
        }
        CAP_CH..=CAP_STATUS | INT_CLR => Kind::Zero,
        INT_RAW | INT_ST => return None,
        VERSION => Kind::Fixed(VERSION_RESET),
        CLK_CFG..VERSION if offset.is_multiple_of(4) => Kind::Kept,
        _ => return None,
    })
}

/// The output a generator sends at a count of `count` of a period of `period`, with time
/// stamps `a` and `b` and actions `actions`, or `None` when no event there acts.
fn outcome(actions: u32, a: u32, b: u32, period: u32, count: u32) -> Option<bool> {
    let events = [
        (UTEP, count == period),
        (UTEB, count == b),
        (UTEA, count == a),
        (UTEZ, count == 0),
    ];
    events
        .into_iter()
        .filter(|&(_, fires)| fires)
        .map(|(field, _)| (actions >> field) & 0x3)
        .find(|&action| action != 0)
        .map(|action| action == HIGH)
}

impl Timer {
    fn new() -> Timer {
        Timer {
            run: None,
            period: TIMER_CFG0_RESET >> PERIOD_SHIFT,
            pending: None,
        }
    }
}

impl Operator {
    fn new() -> Operator {
        Operator {
            active: [0; SLOTS],
            pending: [None; SLOTS],
        }
    }
}

impl Unit {
    fn new() -> Unit {
        let mut regs = [0; WORDS];
        for timer in 0..TIMERS as u32 {
            regs[((TIMER_BASE + timer * TIMER) / 4) as usize] = TIMER_CFG0_RESET;
        }
        for op in 0..OPERATORS as u32 {
            let base = OPERATOR_BASE + op * OPERATOR;
            regs[((base + GEN_FORCE) / 4) as usize] = GEN_FORCE_RESET;
            regs[((base + DT_CFG) / 4) as usize] = DT_CFG_RESET;
        }
        regs[(UPDATE_CFG / 4) as usize] = UPDATE_CFG_RESET;
        Unit {
            regs,
            timers: [Timer::new(); TIMERS],
            operators: [Operator::new(); OPERATORS],
            level: [false; GENERATORS],
            edges: Vec::new(),
            settled: Tick(0),
        }
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[(offset / 4) as usize]
    }

    /// The timer operator `op` follows.
    fn timer_of(&self, op: usize) -> usize {
        ((self.reg(OPERATOR_TIMERSEL) >> (2 * op)) & 0x3) as usize
    }

    /// The update method of operator `op`'s slot `slot`.
    fn method(&self, op: usize, slot: usize) -> u32 {
        let base = OPERATOR_BASE + op as u32 * OPERATOR;
        match slot {
            SLOT_A => self.reg(base + GEN_STMP_CFG) & 0xf,
            SLOT_B => (self.reg(base + GEN_STMP_CFG) >> 4) & 0xf,
            _ => self.reg(base + GEN_CFG0) & 0xf,
        }
    }

    /// The counts in one period of timer `timer` at which an event fires, from 0, distinct
    /// and in order.
    fn counts(&self, timer: usize) -> Vec<u32> {
        let period = self.timers[timer].period;
        let mut counts = vec![0, period];
        for op in (0..OPERATORS).filter(|&op| self.timer_of(op) == timer) {
            let active = self.operators[op].active;
            counts.extend(
                [active[SLOT_A], active[SLOT_B]]
                    .into_iter()
                    .filter(|&c| c <= period),
            );
        }
        counts.sort_unstable();
        counts.dedup();
        counts
    }

    /// The event instants of timer `timer` after `after`, with their counts, over its next
    /// `periods` periods, as its active registers stand.
    fn instants(&self, timer: usize, after: Tick, periods: u64) -> Vec<(Tick, u32)> {
        let Some(run) = self.timers[timer].run else {
            return Vec::new();
        };
        let span = u64::from(self.timers[timer].period) + 1;
        let counts = self.counts(timer);
        let mut instants = Vec::new();
        for k in 0..=periods {
            let base = run.tez.0 + k * span * run.pt;
            for &count in &counts {
                let at = Tick(base + u64::from(count) * run.pt);
                if at > after {
                    instants.push((at, count));
                }
            }
        }
        instants
    }

    /// The next event instant of a counting timer, after the last one that took effect.
    fn next_instant(&self) -> Option<(Tick, usize, u32)> {
        (0..TIMERS)
            .filter_map(|timer| {
                let (at, count) = *self.instants(timer, self.settled, 1).first()?;
                Some((at, timer, count))
            })
            .min()
    }

    /// Whether a shadow of timer `timer`, or of an operator that follows it, waits for an event.
    fn waits(&self, timer: usize) -> bool {
        self.timers[timer].pending.is_some()
            || (0..OPERATORS).any(|op| {
                self.timer_of(op) == timer && self.operators[op].pending.iter().any(Option::is_some)
            })
    }

    /// The tick of the next output change, or of the next event at which a shadow moves.
    fn next(&self) -> Option<Tick> {
        (0..TIMERS)
            .filter_map(|timer| {
                let instants = self.instants(timer, self.settled, 2);
                if self.waits(timer) {
                    return instants.first().map(|&(at, _)| at);
                }
                let mut level = self.level;
                instants.into_iter().find_map(|(at, count)| {
                    let mut moved = false;
                    for g in self.generators_of(timer) {
                        if let Some(to) = self.resolve(g, count) {
                            moved |= level[g] != to;
                            level[g] = to;
                        }
                    }
                    moved.then_some(at)
                })
            })
            .min()
    }

    /// The generators of the operators that follow timer `timer`.
    fn generators_of(&self, timer: usize) -> impl Iterator<Item = usize> + '_ {
        (0..OPERATORS)
            .filter(move |&op| self.timer_of(op) == timer)
            .flat_map(|op| [2 * op, 2 * op + 1])
    }

    /// What generator `g` sends at a count of `count` of its timer, from the active registers.
    fn resolve(&self, g: usize, count: u32) -> Option<bool> {
        let op = &self.operators[g / 2];
        let period = self.timers[self.timer_of(g / 2)].period;
        let actions = op.active[2 + g % 2];
        outcome(actions, op.active[SLOT_A], op.active[SLOT_B], period, count)
    }

    /// Lets every event at or before `through` take effect, in time order.
    fn settle(&mut self, through: Tick) {
        while let Some((at, timer, count)) = self.next_instant().filter(|&(at, ..)| at <= through) {
            self.fire(timer, at, count);
            self.settled = at;
        }
        self.settled = self.settled.max(through);
    }

    /// The events of timer `timer` at `at`, a count of `count`: a TEZ starts a period, the
    /// shadows its update methods name move, and each generator that follows it acts.
    fn fire(&mut self, timer: usize, at: Tick, count: u32) {
        let zero = count == 0;
        if zero {
            let state = &mut self.timers[timer];
            if let Some(run) = &mut state.run {
                run.tez = at;
            }
            if let Some(period) = state.pending.take() {
                state.period = period;
            }
        }
        let tep = count == self.timers[timer].period;
        for op in 0..OPERATORS {
            if self.timer_of(op) != timer {
                continue;
            }
            for slot in 0..SLOTS {
                let method = self.method(op, slot);
                let due = (zero && method & ON_TEZ != 0) || (tep && method & ON_TEP != 0);
                if due && let Some(value) = self.operators[op].pending[slot].take() {
                    self.operators[op].active[slot] = value;
                }
            }
        }
        let generators: Vec<usize> = self.generators_of(timer).collect();
        for g in generators {
            if let Some(level) = self.resolve(g, count) {
                self.drive(at, g, level);
            }
        }
    }

    fn drive(&mut self, at: Tick, g: usize, level: bool) {
        if self.level[g] != level {
            self.level[g] = level;
            self.edges.push(Edge {
                at,
                signal: g as u16,
                level,
            });
        }
    }

    fn counts_any(&self) -> bool {
        self.timers.iter().any(|t| t.run.is_some())
    }

    /// Moves every shadow of operator `op`, or of every operator and timer, to its active
    /// register at `now`, as a force-update toggle does.
    fn force(&mut self, op: Option<usize>) -> Result<(), &'static str> {
        if op.is_none() {
            for timer in &mut self.timers {
                if let Some(period) = timer.pending.take() {
                    if timer.run.is_some() && period != timer.period {
                        return Err("period_change_while_running");
                    }
                    timer.period = period;
                }
            }
        }
        for (k, operator) in self.operators.iter_mut().enumerate() {
            if op.is_none_or(|op| op == k) {
                for slot in 0..SLOTS {
                    if let Some(value) = operator.pending[slot].take() {
                        operator.active[slot] = value;
                    }
                }
            }
        }
        Ok(())
    }

    /// Writes slot `slot` of operator `op`'s shadow: to the active register at once when its
    /// update method is 0, else to wait for its event.
    fn shadow(&mut self, op: usize, slot: usize, value: u32) {
        if self.method(op, slot) == 0 {
            self.operators[op].active[slot] = value;
            self.operators[op].pending[slot] = None;
        } else {
            self.operators[op].pending[slot] = Some(value);
        }
    }

    /// Starts timer `timer` at `now`, at a count of 0, with `pt` ticks a `PT_clk` cycle.
    fn start(&mut self, timer: usize, now: Tick, pt: u64) {
        self.timers[timer].run = Some(Run { tez: now, pt });
        self.fire(timer, now, 0);
    }

    fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        crypto: u64,
    ) -> Result<bool, &'static str> {
        let Some(kind) = kind(offset) else {
            return Ok(false);
        };
        self.settle(now);
        let old = self.reg(offset);
        match kind {
            Kind::Fixed(_) | Kind::Zero => return Ok(true),
            Kind::Kept => {}
        }
        match offset {
            CLK_CFG if self.counts_any() && (old ^ value) & CLK_PRESCALE != 0 => {
                return Err("clock_prescale_while_running");
            }
            TIMER_BASE..TIMER_SYNCI_CFG => {
                let timer = ((offset - TIMER_BASE) / TIMER) as usize;
                match (offset - TIMER_BASE) % TIMER {
                    TIMER_CFG0 => return self.write_cfg0(timer, value).map(|()| true),
                    TIMER_CFG1 => return self.write_cfg1(timer, now, value, crypto).map(|()| true),
                    TIMER_SYNC if value & SYNCI_EN != 0 || (old ^ value) & SYNC_SW != 0 => {
                        return Err("sync");
                    }
                    _ => {}
                }
            }
            OPERATOR_TIMERSEL if (0..OPERATORS).any(|op| (value >> (2 * op)) & 0x3 == 3) => {
                return Err("operator_timer");
            }
            OPERATOR_BASE..FAULT_DETECT => {
                let op = ((offset - OPERATOR_BASE) / OPERATOR) as usize;
                return self.write_operator(op, (offset - OPERATOR_BASE) % OPERATOR, old, value);
            }
            FAULT_DETECT if value & FAULT_EN != 0 => return Err("fault"),
            FAULT_DETECT => {
                self.regs[(offset / 4) as usize] = value & !FAULT_EVENTS;
                return Ok(true);
            }
            CAP_TIMER_CFG if value & CAP_TIMER_ON != 0 => return Err("capture"),
            CAP_CH_CFG..CAP_CH if value & CAP_ON != 0 => return Err("capture"),
            UPDATE_CFG => {
                if value & UP_EN != UP_EN {
                    return Err("shadow_update_disabled");
                }
                self.regs[(offset / 4) as usize] = value;
                if (old ^ value) & GLOBAL_FORCE_UP != 0 {
                    self.force(None)?;
                }
                for op in 0..OPERATORS {
                    if (old ^ value) & (1 << (2 * op + 3)) != 0 {
                        self.force(Some(op))?;
                    }
                }
                return Ok(true);
            }
            _ => {}
        }
        self.regs[(offset / 4) as usize] = value;
        Ok(true)
    }

    fn write_cfg0(&mut self, timer: usize, value: u32) -> Result<(), &'static str> {
        let method = (value >> PERIOD_UPMETHOD_SHIFT) & 0x3;
        if method & 0x2 != 0 {
            return Err("period_sync_update");
        }
        self.regs[((TIMER_BASE + timer as u32 * TIMER) / 4) as usize] = value;
        let period = (value >> PERIOD_SHIFT) & PERIOD;
        let state = &mut self.timers[timer];
        if method == 0 {
            if state.run.is_some() && period != state.period {
                return Err("period_change_while_running");
            }
            state.period = period;
            state.pending = None;
        } else {
            if state.run.is_some() && period == 0 {
                return Err("period_zero");
            }
            state.pending = Some(period);
        }
        Ok(())
    }

    fn write_cfg1(
        &mut self,
        timer: usize,
        now: Tick,
        value: u32,
        crypto: u64,
    ) -> Result<(), &'static str> {
        let start = value & START;
        let mode = (value >> MOD_SHIFT) & 0x3;
        if mode >= 2 {
            return Err("count_mode");
        }
        if start > 4 {
            return Err("timer_start");
        }
        if start >= 3 {
            return Err("timer_stop");
        }
        let counts = self.timers[timer].run.is_some();
        if counts && mode == 0 {
            return Err("timer_freeze");
        }
        if counts && start < 2 {
            return Err("timer_stop");
        }
        self.regs[((TIMER_BASE + timer as u32 * TIMER + TIMER_CFG1) / 4) as usize] = value;
        if counts || start != 2 {
            return Ok(());
        }
        if mode == 0 {
            return Err("timer_start_frozen");
        }
        let state = &self.timers[timer];
        if state.pending.unwrap_or(state.period) == 0 {
            return Err("period_zero");
        }
        let group = u64::from(self.reg(CLK_CFG) & CLK_PRESCALE) + 1;
        let cfg0 = self.reg(TIMER_BASE + timer as u32 * TIMER + TIMER_CFG0);
        let prescale = u64::from(cfg0 & TIMER_PRESCALE) + 1;
        self.start(timer, now, crypto * group * prescale);
        Ok(())
    }

    fn write_operator(
        &mut self,
        op: usize,
        reg: u32,
        old: u32,
        value: u32,
    ) -> Result<bool, &'static str> {
        let offset = OPERATOR_BASE + op as u32 * OPERATOR + reg;
        let updates = |methods: &[u32]| {
            if methods.iter().any(|m| m & (ON_SYNC | HOLD) != 0) {
                Err("update_method")
            } else {
                Ok(())
            }
        };
        match reg {
            GEN_STMP_CFG => {
                updates(&[value & 0xf, (value >> 4) & 0xf])?;
                self.regs[(offset / 4) as usize] = value & !(0x3 << SHDW_FULL_SHIFT);
                for slot in [SLOT_A, SLOT_B] {
                    if self.method(op, slot) == 0 {
                        self.force_slot(op, slot);
                    }
                }
                return Ok(true);
            }
            GEN_CFG0 => {
                updates(&[value & 0xf])?;
                self.regs[(offset / 4) as usize] = value;
                if value & 0xf == 0 {
                    self.force_slot(op, 2);
                    self.force_slot(op, 3);
                }
                return Ok(true);
            }
            GEN_TSTMP_A | GEN_TSTMP_B => {
                self.regs[(offset / 4) as usize] = value;
                let slot = if reg == GEN_TSTMP_A { SLOT_A } else { SLOT_B };
                self.shadow(op, slot, value & 0xffff);
                return Ok(true);
            }
            GEN_A | GEN_B => {
                if (0..6).any(|k| (value >> (2 * k)) & 0x3 == TOGGLE) {
                    return Err("toggle_action");
                }
                if value & UT01 != 0 {
                    return Err("trigger_event");
                }
                self.regs[(offset / 4) as usize] = value;
                let slot = if reg == GEN_A { 2 } else { 3 };
                self.shadow(op, slot, value & 0xff_ffff);
                return Ok(true);
            }
            GEN_FORCE if value & CNTUFORCE != 0 || (old ^ value) & NCIFORCE != 0 => {
                return Err("software_force");
            }
            DT_CFG if value & DT_SWITCHES != DT_BYPASS => return Err("dead_time"),
            CARRIER_CFG if value & CARRIER_EN != 0 => return Err("carrier"),
            FH_CFG0 if value & FH_ENABLES != 0 => return Err("fault_handler"),
            FH_CFG1 if (old ^ value) & FH_FORCE != 0 => return Err("fault_handler"),
            _ => {}
        }
        self.regs[(offset / 4) as usize] = value;
        Ok(true)
    }

    fn force_slot(&mut self, op: usize, slot: usize) {
        if let Some(value) = self.operators[op].pending[slot].take() {
            self.operators[op].active[slot] = value;
        }
    }

    fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        let kind = kind(offset)?;
        self.settle(now);
        Some(match kind {
            Kind::Fixed(value) => value,
            Kind::Zero => 0,
            Kind::Kept => {
                let word = self.reg(offset);
                let in_operators = (OPERATOR_BASE..FAULT_DETECT).contains(&offset);
                if in_operators && (offset - OPERATOR_BASE) % OPERATOR == GEN_STMP_CFG {
                    let op = ((offset - OPERATOR_BASE) / OPERATOR) as usize;
                    let pending = self.operators[op].pending;
                    word | u32::from(pending[SLOT_A].is_some()) << SHDW_FULL_SHIFT
                        | u32::from(pending[SLOT_B].is_some()) << (SHDW_FULL_SHIFT + 1)
                } else {
                    word
                }
            }
        })
    }
}

impl Mcpwm {
    pub(crate) fn new() -> Mcpwm {
        Mcpwm {
            units: [Unit::new(), Unit::new()],
        }
    }

    /// Puts unit `unit` back to power-on, as its reset bit does.
    pub(crate) fn reset(&mut self, unit: usize) {
        self.units[unit] = Unit::new();
    }

    /// Reads the register at `offset` of unit `unit` at `now`. `None` for a register not kept.
    pub(crate) fn read(&mut self, unit: usize, now: Tick, offset: u32) -> Option<u32> {
        self.units[unit].read(now, offset)
    }

    /// Writes the register at `offset` of unit `unit` at `now`, with `crypto` ticks a cycle of
    /// `CRYPTO_PWM_CLK`. `Ok(false)` for a register not kept, which drops the write, and `Err`
    /// names a setting the model does not run.
    pub(crate) fn write(
        &mut self,
        unit: usize,
        now: Tick,
        offset: u32,
        value: u32,
        crypto: u64,
    ) -> Result<bool, &'static str> {
        self.units[unit].write(now, offset, value, crypto)
    }

    /// Whether a timer of unit `unit` counts.
    pub(crate) fn counts_unit(&self, unit: usize) -> bool {
        self.units[unit].counts_any()
    }

    /// Lets every event due at or before `through` take effect.
    pub(crate) fn settle(&mut self, through: Tick) {
        for unit in &mut self.units {
            unit.settle(through);
        }
    }

    /// The tick of the next output change, or of the next event at which a shadow moves.
    pub(crate) fn next(&self) -> Option<Tick> {
        self.units.iter().filter_map(Unit::next).min()
    }

    /// Whether output changes wait for the chip to take them.
    pub(crate) fn has_output(&self) -> bool {
        self.units.iter().any(|unit| !unit.edges.is_empty())
    }

    /// The earliest output change waiting to be taken.
    pub(crate) fn first_output(&self) -> Option<Tick> {
        self.units
            .iter()
            .filter_map(|unit| unit.edges.first().map(|edge| edge.at))
            .min()
    }

    /// The changes of the outputs at or before `through`, each on its GPIO matrix signal, in
    /// time order within each unit.
    pub(crate) fn take_edges_through(&mut self, through: Tick) -> Vec<Edge> {
        let mut taken = Vec::new();
        for (unit, state) in self.units.iter_mut().enumerate() {
            let count = state.edges.partition_point(|edge| edge.at <= through);
            taken.extend(state.edges.drain(..count).map(|edge| Edge {
                signal: SIGNALS[unit] + edge.signal,
                ..edge
            }));
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CRYPTO_PWM_CLK` at 160 MHz, 3 ticks.
    const PLL: u64 = 3;
    const LOW: u32 = 1;
    /// `MCPWM_CLK_REG`.
    const CLK: u32 = 0x120;

    fn cfg0(prescale: u32, period: u32, method: u32) -> u32 {
        prescale | period << PERIOD_SHIFT | method << PERIOD_UPMETHOD_SHIFT
    }

    fn op(reg: u32) -> u32 {
        OPERATOR_BASE + reg
    }

    /// The stores IDF's `mcpwm_init(MCPWM_UNIT_0, MCPWM_TIMER_0, ...)` makes for a 50 Hz
    /// up-counting timer at a 1 MHz `PT_clk`, both duties 0 and `MCPWM_DUTY_MODE_0`, at `at`.
    fn init(unit: &mut Unit, at: Tick) {
        let w = |unit: &mut Unit, offset, value| {
            assert_eq!(unit.write(at, offset, value, PLL), Ok(true), "{offset:#x}");
        };
        w(unit, UPDATE_CFG, UPDATE_CFG_RESET | GLOBAL_FORCE_UP);
        w(unit, UPDATE_CFG, UPDATE_CFG_RESET);
        w(unit, CLK_CFG, 15);
        w(unit, TIMER_BASE, cfg0(9, 0xff, 0));
        w(unit, TIMER_BASE + TIMER_CFG1, 1 << MOD_SHIFT);
        w(unit, TIMER_BASE, cfg0(9, 19_999, 0));
        w(unit, OPERATOR_TIMERSEL, 0);
        for (reg, stmp) in [(GEN_TSTMP_A, 0x3), (GEN_TSTMP_B, 0x33)] {
            w(unit, op(reg), 0);
            w(unit, op(GEN_STMP_CFG), stmp);
        }
        let mode0 = |cmp: u32| HIGH << UTEZ | LOW << (UTEA + 2 * cmp);
        w(unit, op(GEN_A), mode0(0));
        w(unit, op(GEN_B), mode0(1));
        w(unit, TIMER_BASE + TIMER_CFG1, 2 | 1 << MOD_SHIFT);
    }

    /// Unit 0's edges on PWM0A through `through`, as (tick, level).
    fn edges_a(unit: &mut Unit, through: Tick) -> Vec<(u64, bool)> {
        unit.settle(through);
        let edges = std::mem::take(&mut unit.edges);
        edges
            .into_iter()
            .filter(|edge| edge.signal == 0)
            .map(|edge| (edge.at.0, edge.level))
            .collect()
    }

    /// A `PT_clk` cycle of 160 MHz over 16 and over 10, 480 ticks: 1 us.
    const US: u64 = 480;

    #[test]
    fn a_servo_timer_sends_its_compare_value_in_microseconds_every_20_ms() {
        let mut unit = Unit::new();
        init(&mut unit, Tick(1000));
        assert!(unit.counts_any());
        assert_eq!(
            unit.timers[0].run,
            Some(Run {
                tez: Tick(1000),
                pt: US
            })
        );
        assert!(
            edges_a(&mut unit, Tick(1000 + 30_000 * US)).is_empty(),
            "duty 0"
        );
        assert_eq!(
            unit.write(Tick(1000 + 30_000 * US), op(GEN_TSTMP_A), 1464, PLL),
            Ok(true)
        );
        let period = 20_000 * US;
        let next_tez = 1000 + 2 * period;
        let edges = edges_a(&mut unit, Tick(next_tez + period + 2000 * US));
        assert_eq!(
            edges,
            [
                (next_tez, true),
                (next_tez + 1464 * US, false),
                (next_tez + period, true),
                (next_tez + period + 1464 * US, false),
            ]
        );
    }

    #[test]
    fn a_compare_update_waits_for_tep_and_the_next_period_uses_it() {
        let mut unit = Unit::new();
        init(&mut unit, Tick(0));
        let period = 20_000 * US;
        unit.write(Tick(10), op(GEN_TSTMP_A), 1000, PLL).unwrap();
        assert_eq!(
            unit.read(Tick(10), op(GEN_STMP_CFG)),
            Some(0x33 | 1 << SHDW_FULL_SHIFT)
        );
        assert_eq!(
            unit.next(),
            Some(Tick(19_999 * US)),
            "the TEP the shadow waits for"
        );
        unit.settle(Tick(19_999 * US));
        assert_eq!(unit.read(Tick(19_999 * US), op(GEN_STMP_CFG)), Some(0x33));
        assert_eq!(unit.next(), Some(Tick(period)));
        unit.write(Tick(period + 500 * US), op(GEN_TSTMP_A), 2000, PLL)
            .unwrap();
        let edges = edges_a(&mut unit, Tick(3 * period - 1));
        assert_eq!(
            edges,
            [
                (period, true),
                (period + 1000 * US, false),
                (2 * period, true),
                (2 * period + 2000 * US, false),
            ]
        );
    }

    #[test]
    fn a_nothing_action_does_not_hide_a_lower_event_and_a_does_not_reach_past_the_period() {
        let mode0 = HIGH << UTEZ | LOW << UTEA;
        assert_eq!(
            outcome(mode0, 0, 0, 99, 0),
            Some(false),
            "TEA beats TEZ at 0"
        );
        assert_eq!(outcome(mode0, 5, 0, 99, 0), Some(true), "TEB does nothing");
        assert_eq!(outcome(mode0, 5, 0, 99, 5), Some(false));
        assert_eq!(
            outcome(mode0, 100, 0, 99, 99),
            None,
            "A past the period never fires"
        );
        let tep = HIGH << UTEZ | LOW << UTEP;
        assert_eq!(
            outcome(tep | HIGH << UTEA, 99, 0, 99, 99),
            Some(false),
            "TEP beats TEA"
        );
    }

    #[test]
    fn a_duty_of_0_stays_low_and_a_compare_past_the_period_stays_high() {
        for (a, high) in [(0, false), (20_000, true)] {
            let mut unit = Unit::new();
            init(&mut unit, Tick(0));
            unit.write(Tick(1), op(GEN_STMP_CFG), 0x30, PLL).unwrap();
            unit.write(Tick(1), op(GEN_TSTMP_A), a, PLL).unwrap();
            let edges = edges_a(&mut unit, Tick(100_000 * US));
            let want = if high {
                vec![(20_000 * US, true)]
            } else {
                vec![]
            };
            assert_eq!(edges, want, "A {a}");
            assert_eq!(unit.next(), None, "A {a}");
        }
    }

    #[test]
    fn a_settle_split_anywhere_sends_the_same_edges() {
        let run = |splits: &[u64]| {
            let mut unit = Unit::new();
            init(&mut unit, Tick(7));
            unit.write(Tick(9), op(GEN_TSTMP_A), 1500, PLL).unwrap();
            unit.write(Tick(9), op(GEN_TSTMP_B), 700, PLL).unwrap();
            let mut edges = Vec::new();
            for &at in splits {
                unit.settle(Tick(at));
                edges.append(&mut unit.edges);
            }
            edges
        };
        let end = 70_000 * US;
        let straight = run(&[end]);
        assert_eq!(
            straight.len(),
            12,
            "A and B rise and fall in each of 3 periods"
        );
        for step in [3361, 700 * US + 1, 1464 * US, 20_000 * US - 1] {
            let splits: Vec<u64> = (1..)
                .map(|k| k * step)
                .take_while(|&t| t < end)
                .chain([end])
                .collect();
            assert_eq!(run(&splits), straight, "step {step}");
        }
    }

    #[test]
    fn next_is_each_output_change() {
        let mut unit = Unit::new();
        init(&mut unit, Tick(0));
        unit.write(Tick(0), op(GEN_TSTMP_A), 1464, PLL).unwrap();
        let mut seen = Vec::new();
        while let Some(at) = unit.next().filter(|&at| at.0 < 50_000 * US) {
            unit.settle(at);
            seen.extend(
                unit.edges
                    .drain(..)
                    .map(|edge| (edge.at.0 / US, edge.level)),
            );
        }
        assert_eq!(
            seen,
            [
                (20_000, true),
                (21_464, false),
                (40_000, true),
                (41_464, false)
            ]
        );
    }

    #[test]
    fn a_setting_the_model_does_not_run_is_refused() {
        let refused = |offset: u32, value: u32, why: &str| {
            let mut unit = Unit::new();
            init(&mut unit, Tick(0));
            assert_eq!(
                unit.write(Tick(5), offset, value, PLL),
                Err(why),
                "{offset:#x}"
            );
        };
        let cfg1 = TIMER_BASE + TIMER_CFG1;
        refused(cfg1, 2 | 2 << MOD_SHIFT, "count_mode");
        refused(cfg1, 2 | 3 << MOD_SHIFT, "count_mode");
        refused(cfg1, 1 << MOD_SHIFT, "timer_stop");
        refused(cfg1, 3 | 1 << MOD_SHIFT, "timer_stop");
        refused(cfg1, 2, "timer_freeze");
        refused(TIMER_BASE, cfg0(9, 999, 0), "period_change_while_running");
        refused(TIMER_BASE, cfg0(9, 999, 2), "period_sync_update");
        refused(TIMER_BASE, cfg0(9, 0, 1), "period_zero");
        refused(CLK_CFG, 7, "clock_prescale_while_running");
        refused(TIMER_BASE + TIMER_SYNC, SYNCI_EN, "sync");
        refused(TIMER_BASE + TIMER_SYNC, SYNC_SW, "sync");
        refused(op(GEN_STMP_CFG), ON_SYNC, "update_method");
        refused(op(GEN_STMP_CFG), HOLD << 4, "update_method");
        refused(op(GEN_CFG0), HOLD, "update_method");
        refused(op(GEN_A), TOGGLE << UTEA, "toggle_action");
        refused(op(GEN_B), 1 << 8, "trigger_event");
        refused(op(GEN_FORCE), GEN_FORCE_RESET | 1 << 6, "software_force");
        refused(op(GEN_FORCE), GEN_FORCE_RESET | 1 << 10, "software_force");
        refused(op(DT_CFG), 0, "dead_time");
        refused(op(DT_CFG), DT_BYPASS | 1 << 9, "dead_time");
        refused(op(CARRIER_CFG), CARRIER_EN, "carrier");
        refused(op(FH_CFG0), 1 << 4, "fault_handler");
        refused(op(FH_CFG1), 1 << 4, "fault_handler");
        refused(FAULT_DETECT, 1, "fault");
        refused(CAP_TIMER_CFG, 1, "capture");
        refused(CAP_CH_CFG + 8, 1, "capture");
        refused(UPDATE_CFG, UPDATE_CFG_RESET & !1, "shadow_update_disabled");
        refused(OPERATOR_TIMERSEL, 3 << 2, "operator_timer");
        let mut unit = Unit::new();
        assert_eq!(unit.write(Tick(0), cfg1, 2, PLL), Err("timer_start_frozen"));
    }

    #[test]
    fn the_kept_registers_read_back_and_the_rest_are_not_kept() {
        let mut unit = Unit::new();
        assert_eq!(unit.read(Tick(0), TIMER_BASE), Some(TIMER_CFG0_RESET));
        assert_eq!(unit.read(Tick(0), UPDATE_CFG), Some(UPDATE_CFG_RESET));
        assert_eq!(unit.read(Tick(0), op(DT_CFG)), Some(DT_BYPASS));
        assert_eq!(unit.read(Tick(0), VERSION), Some(VERSION_RESET));
        assert_eq!(unit.read(Tick(0), TIMER_BASE + TIMER_STATUS), None);
        assert_eq!(unit.read(Tick(0), INT_RAW), None);
        assert_eq!(unit.read(Tick(0), INT_ST), None);
        assert_eq!(unit.read(Tick(0), CAP_CH), Some(0));
        assert_eq!(unit.read(Tick(0), CLK + 8), None);
        init(&mut unit, Tick(0));
        let cfg1 = TIMER_BASE + TIMER_CFG1;
        assert_eq!(unit.read(Tick(9), cfg1), Some(2 | 1 << MOD_SHIFT));
        assert_eq!(
            unit.write(Tick(9), cfg1, 2 | 1 << MOD_SHIFT, PLL),
            Ok(true),
            "runs on"
        );
        assert_eq!(unit.write(Tick(9), VERSION, 0, PLL), Ok(true));
        assert_eq!(unit.read(Tick(9), VERSION), Some(VERSION_RESET));
    }
}
