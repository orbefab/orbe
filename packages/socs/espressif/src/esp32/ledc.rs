//! The LED PWM: 8 high-speed and 8 low-speed channels, each with 4 timers to choose from.
//!
//! A timer counts source clocks divided by `DIV_NUM`, which has 8 fraction bits, and overflows
//! at `2^DUTY_RES`. The source is the APB clock or `REF_TICK`. A channel is high from the count
//! `HPOINT` for `DUTY` counts. `DUTY_START` takes both at the timer's next overflow, and then
//! adds or subtracts `DUTY_SCALE` after every `DUTY_CYCLE` overflows, `DUTY_NUM` times. The end
//! of that raises the channel's interrupt, and clears `DUTY_START`, which IDF waits for before
//! the next change.
//!
//! A new divider or resolution of a high-speed timer takes effect at its next overflow, and at
//! once in a reset. A low-speed timer takes one only with `PARA_UP`, and a low-speed channel its
//! `HPOINT` and `DUTY`.
//!
//! The manual leaves three things open, and the model takes the plain reading of each. The long
//! ones of 256 divided clocks fall "evenly", so each count comes at the last source clock before
//! its exact time. A low-speed timer with `PARA_UP` waits for its overflow. A low-speed channel's
//! `DUTY_START` waits for the `PARA_UP` that IDF stores after it, or a fast timer would take the
//! old duty in between. A `DUTY_START` stored while the last one is still set starts nothing.
//!
//! Nothing is counted step by step. Each question is answered from the tick the timer last
//! started at, so a channel nobody watches costs nothing.
//!
//! The model refuses the 8 MHz oscillator, a duty with fraction bits, a change to a fade that
//! runs, which the manual rules out, and a full duty at 20 bits, which IDF's `ledc_channel_config`
//! says the chip gets wrong. It runs a period of fewer than 8 source clocks, below the manual's
//! limit, as the formula has it.
//!
//! ESP32 TRM v5.9, chapter 28, and IDF v5.5.5, `components/soc/esp32/register/soc/ledc_reg.h`
//! and `components/hal/esp32/include/hal/ledc_ll.h`.

use super::blocks::Refused;
use super::uart::Clocks;
use crate::s3::Tick;

pub(crate) const BASE: u32 = 0x3ff5_9000;
pub(crate) const CHANNELS: usize = 16;
const TIMERS: usize = 8;
const PART: &str = "the LED PWM (LEDC)";

/// The registers of one channel, the 8 high-speed ones first.
const CHANNEL: u32 = 0x14;
const CONF0: u32 = 0x00;
const HPOINT: u32 = 0x04;
const DUTY: u32 = 0x08;
const CONF1: u32 = 0x0c;
const DUTY_R: u32 = 0x10;
/// `LEDC_HSTIMER0_CONF_REG`, each timer's value after its settings.
const TIMER: u32 = 0x140;
const INT_RAW: u32 = 0x180;
const INT_ST: u32 = 0x184;
const INT_ENA: u32 = 0x188;
const INT_CLR: u32 = 0x18c;
const CONF: u32 = 0x190;
const DATE: u32 = 0x1fc;
const DATE_VALUE: u32 = 0x1603_1700;

/// `LEDC_CLK_EN`, in channel 0's `CONF0`.
const CLK_EN: u32 = 1 << 31;
const PARA_UP: u32 = 1 << 4;
const IDLE_LV: u32 = 1 << 3;
const SIG_OUT_EN: u32 = 1 << 2;
const TIMER_SEL: u32 = 0x3;

const DUTY_START: u32 = 1 << 31;
const DUTY_INC: u32 = 1 << 30;

const LOW_SPEED_PARA_UP: u32 = 1 << 26;
/// `LEDC_TICK_SEL_HSTIMERx`: the APB clock, or `REF_TICK` when clear.
const TICK_SEL: u32 = 1 << 25;
const RST: u32 = 1 << 24;
const PAUSE: u32 = 1 << 23;
const DIV_SHIFT: u32 = 5;
const DIV_MASK: u32 = 0x3_ffff;
const DUTY_RES: u32 = 0x1f;
const MAX_BITS: u32 = 20;
/// `LEDC_APB_CLK_SEL`: the low-speed timers' fast source is the APB clock, not the 8 MHz one.
const APB_CLK_SEL: u32 = 1 << 0;

/// The interrupt bits: 8 timers' overflows, then 16 channels' ends of a duty change.
const FADE_SHIFT: usize = 8;
const INTERRUPTS: u32 = 0x00ff_ffff;

fn refused(what: &'static str) -> Result<(), Refused> {
    Err(Refused::Setting(PART, what))
}

/// What a timer counts by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rate {
    /// Ticks per source clock.
    clock: u64,
    /// Source clocks per count, with 8 fraction bits.
    divider: u64,
    bits: u32,
}

#[derive(Clone, Debug)]
struct Timer {
    conf: u32,
    /// The settings the divider and the counter take, and the ones they run on.
    wanted: Rate,
    rate: Rate,
    /// The overflow at which it takes `wanted`.
    turn: u64,
    /// The tick, the count and the number of overflows so far where it last started or changed.
    origin: Tick,
    first: u64,
    passed: u64,
    /// The overflows its interrupt bit has been cleared through.
    seen: u64,
}

impl Timer {
    fn new(clocks: Clocks) -> Timer {
        let rate = Rate {
            clock: clocks.ref_tick,
            divider: 0,
            bits: 0,
        };
        Timer {
            conf: RST,
            wanted: rate,
            rate,
            turn: 0,
            origin: Tick(0),
            first: 0,
            passed: 0,
            seen: 0,
        }
    }

    fn counts(&self) -> bool {
        self.conf & (RST | PAUSE) == 0
    }

    /// The counts from its last overflow before `origin` to `now`.
    fn counted(&self, now: Tick) -> u64 {
        if !self.counts() {
            return self.first;
        }
        let clocks = (now.0 - self.origin.0) / self.rate.clock;
        self.first + ((clocks + 1) * 256 - 1) / self.rate.divider
    }

    fn value(&self, now: Tick) -> u64 {
        self.counted(now) & ((1 << self.rate.bits) - 1)
    }

    fn overflows(&self, now: Tick) -> u64 {
        self.passed + (self.counted(now) >> self.rate.bits)
    }

    /// The tick at which it counts `value` after overflow `overflow`, while it counts.
    fn at(&self, overflow: u64, value: u64) -> Tick {
        let counts = ((overflow - self.passed) << self.rate.bits) + value - self.first;
        Tick(self.origin.0 + ((counts * self.rate.divider) >> 8) * self.rate.clock)
    }

    /// The tick of overflow `overflow`, while it counts.
    fn overflow(&self, overflow: u64) -> Option<Tick> {
        self.counts().then(|| self.at(overflow, 0))
    }

    /// Starts a stretch at `now` from where it stands.
    fn anchor(&mut self, now: Tick) {
        (self.first, self.passed) = (self.value(now), self.overflows(now));
        self.origin = now;
    }

    /// The tick its new settings take effect.
    fn turns(&self) -> Option<Tick> {
        let waits = self.wanted != self.rate;
        waits.then(|| self.overflow(self.turn)).flatten()
    }

    /// Takes new settings if their overflow is no later than `now`.
    fn settle(&mut self, now: Tick) {
        if let Some(at) = self.turns().filter(|&at| at <= now) {
            (self.origin, self.first, self.passed) = (at, 0, self.turn);
            self.rate = self.wanted;
        }
    }

    fn reset(&mut self, now: Tick) {
        self.passed = self.overflows(now);
        (self.origin, self.first) = (now, 0);
        self.rate = self.wanted;
    }
}

/// A duty change on its way: the steps after the overflow that took it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fade {
    from: u32,
    step: i64,
    /// How many steps, and the overflows each takes.
    count: u64,
    cycle: u64,
}

impl Fade {
    fn new(from: u32, conf1: u32) -> Fade {
        let scale = i64::from(conf1 & 0x3ff);
        Fade {
            from,
            step: if conf1 & DUTY_INC != 0 { scale } else { -scale },
            count: u64::from(conf1 >> 20 & 0x3ff),
            cycle: u64::from(conf1 >> 10 & 0x3ff),
        }
    }

    /// The duty `passed` overflows after the one that took it.
    fn duty(&self, passed: u64) -> u32 {
        let steps = (passed / self.cycle).min(self.count);
        (i64::from(self.from) + self.step * steps as i64) as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    None,
    /// A low-speed channel's `DUTY_START` waits for `PARA_UP`.
    Asked,
    /// The registers are taken at this overflow of the timer.
    Waits(u64),
    /// They were taken at this one. It may lie before the first of a timer chosen since.
    Runs(i64, Fade),
}

#[derive(Clone, Debug)]
struct Channel {
    conf0: u32,
    conf1: u32,
    /// `HPOINT` and `DUTY` as stored, and as `DUTY_START` would take them.
    stored: [u32; 2],
    offered: [u32; 2],
    /// The high point and the duty the output runs on, a fade's steps apart.
    hpoint: u32,
    duty: u32,
    change: Change,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            conf0: 0,
            conf1: DUTY_INC,
            stored: [0; 2],
            offered: [0; 2],
            hpoint: 0,
            duty: 0,
            change: Change::None,
        }
    }

    fn fade(&self) -> Fade {
        Fade::new(self.offered[1] >> 4, self.conf1)
    }

    /// The overflow at which its change ends.
    fn ends(&self) -> Option<u64> {
        let length = |fade: Fade| fade.count * fade.cycle;
        match self.change {
            Change::None | Change::Asked => None,
            Change::Waits(at) => Some(at + length(self.fade())),
            Change::Runs(at, fade) => Some((at + length(fade) as i64) as u64),
        }
    }

    /// Brings its change to overflow `now`, and returns whether it ended.
    fn settle(&mut self, now: u64) -> bool {
        if let Change::Waits(at) = self.change
            && at <= now
        {
            self.hpoint = self.offered[0];
            self.change = Change::Runs(at as i64, self.fade());
        }
        let ended = self.ends().is_some_and(|end| end <= now);
        if let Change::Runs(at, fade) = self.change {
            self.duty = fade.duty((now as i64 - at) as u64);
            if ended {
                self.change = Change::None;
            }
        }
        ended
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Ledc {
    clocks: Clocks,
    channels: [Channel; CHANNELS],
    timers: [Timer; TIMERS],
    /// The channels' interrupt bits.
    ended: u32,
    int_ena: u32,
    conf: u32,
}

impl Ledc {
    pub(crate) fn new(clocks: Clocks) -> Ledc {
        Ledc {
            clocks,
            channels: std::array::from_fn(|_| Channel::new()),
            timers: std::array::from_fn(|_| Timer::new(clocks)),
            ended: 0,
            int_ena: 0,
            conf: 0,
        }
    }

    /// Whether a timer counts, so its clock may not stop.
    pub(crate) fn counts(&self) -> bool {
        self.timers.iter().any(Timer::counts)
    }

    pub(crate) fn reclock(&mut self, now: Tick, clocks: Clocks) {
        if clocks == self.clocks {
            return;
        }
        self.settle(now);
        self.clocks = clocks;
        for index in 0..TIMERS {
            let clock = self.clock(self.timers[index].conf);
            let timer = &mut self.timers[index];
            timer.anchor(now);
            (timer.wanted.clock, timer.rate.clock) = (clock, clock);
        }
    }

    fn clock(&self, conf: u32) -> u64 {
        if conf & TICK_SEL != 0 {
            self.clocks.apb
        } else {
            self.clocks.ref_tick
        }
    }

    /// The timer channel `index` counts by.
    fn timer_of(&self, index: usize) -> usize {
        index / 8 * 4 + (self.channels[index].conf0 & TIMER_SEL) as usize
    }

    /// Brings every timer and channel to `now`.
    pub(crate) fn settle(&mut self, now: Tick) {
        for timer in &mut self.timers {
            timer.settle(now);
        }
        for index in 0..CHANNELS {
            if self.channels[index].change != Change::None {
                let overflows = self.timers[self.timer_of(index)].overflows(now);
                let ended = self.channels[index].settle(overflows);
                self.ended |= u32::from(ended) << (FADE_SHIFT + index);
            }
        }
    }

    fn raw(&self, now: Tick) -> u32 {
        let timers = self.timers.iter().enumerate();
        let past = timers.filter(|(_, timer)| timer.overflows(now) > timer.seen);
        past.fold(self.ended, |bits, (index, _)| bits | 1 << index)
    }

    /// Whether the interrupt line is high at `now`, the tick it was last settled to.
    pub(crate) fn interrupt(&self, now: Tick) -> bool {
        self.int_ena != 0 && self.raw(now) & self.int_ena != 0
    }

    /// The level of channel `index` at `now`, the tick it was last settled to.
    pub(crate) fn level(&self, index: usize, now: Tick) -> bool {
        let channel = &self.channels[index];
        if channel.conf0 & SIG_OUT_EN == 0 {
            return channel.conf0 & IDLE_LV != 0;
        }
        let value = self.timers[self.timer_of(index)].value(now);
        let hpoint = u64::from(channel.hpoint);
        (hpoint..hpoint + u64::from(channel.duty)).contains(&value)
    }

    /// The first tick after `now` at which channel `index` may change its level.
    fn turns(&self, index: usize, now: Tick) -> Option<Tick> {
        let channel = &self.channels[index];
        let timer = &self.timers[self.timer_of(index)];
        if channel.conf0 & SIG_OUT_EN == 0 || !timer.counts() {
            return None;
        }
        let [hpoint, duty] = [channel.hpoint, channel.duty].map(u64::from);
        let (value, period) = (timer.value(now), 1 << timer.rate.bits);
        let overflows = timer.overflows(now);
        let steady = duty == 0 || hpoint == 0 && duty >= period;
        let settled = matches!(channel.change, Change::None | Change::Asked);
        if steady && settled && timer.wanted == timer.rate {
            return None;
        }
        let edges = [hpoint, hpoint + duty];
        let edge = (edges.into_iter()).find(|&edge| duty != 0 && value < edge && edge < period);
        Some(match edge {
            Some(edge) => timer.at(overflows, edge),
            None => timer.at(overflows + 1, 0),
        })
    }

    /// The first tick after `now` at which its interrupt may rise, or a channel of `watched` may
    /// change its level.
    pub(crate) fn next(&self, now: Tick, watched: u32) -> Option<Tick> {
        let mut next = None::<Tick>;
        let mut take = |at: Option<Tick>| {
            next = [next, at].into_iter().flatten().min();
        };
        for index in (0..CHANNELS).filter(|index| watched >> index & 1 != 0) {
            take(self.turns(index, now));
        }
        let waits = self.int_ena & !self.raw(now);
        if waits != 0 {
            // A new rate moves every overflow after the next.
            self.timers.iter().for_each(|timer| take(timer.turns()));
        }
        for bit in (0..32usize).filter(|bit| waits >> bit & 1 != 0) {
            take(match bit.checked_sub(FADE_SHIFT) {
                None => self.timers[bit].overflow(self.timers[bit].overflows(now) + 1),
                Some(index) => {
                    let ends = self.channels[index].ends();
                    ends.and_then(|end| self.timers[self.timer_of(index)].overflow(end))
                }
            });
        }
        next
    }

    /// The register at `offset`, once settled to `now`.
    pub(crate) fn read(&self, now: Tick, offset: u32) -> Option<u32> {
        Some(match offset {
            _ if offset < TIMER => {
                let channel = &self.channels[(offset / CHANNEL) as usize];
                match offset % CHANNEL {
                    CONF0 => channel.conf0,
                    HPOINT => channel.stored[0],
                    DUTY => channel.stored[1],
                    CONF1 => {
                        let starts = channel.change != Change::None;
                        channel.conf1 | if starts { DUTY_START } else { 0 }
                    }
                    DUTY_R => channel.duty << 4,
                    _ => return None,
                }
            }
            TIMER..INT_RAW => {
                let timer = &self.timers[((offset - TIMER) / 8) as usize];
                match offset & 4 {
                    0 => timer.conf,
                    _ => timer.value(now) as u32,
                }
            }
            INT_RAW => self.raw(now),
            INT_ST => self.raw(now) & self.int_ena,
            INT_ENA => self.int_ena,
            INT_CLR => 0,
            CONF => self.conf,
            DATE => DATE_VALUE,
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        self.settle(now);
        let stored = match offset {
            _ if offset < TIMER => {
                self.write_channel(now, (offset / CHANNEL) as usize, offset % CHANNEL, value)
            }
            TIMER..INT_RAW if offset & 4 == 0 => {
                self.write_timer(now, ((offset - TIMER) / 8) as usize, value);
                Ok(())
            }
            INT_ENA => {
                self.int_ena = value & INTERRUPTS;
                Ok(())
            }
            INT_CLR => {
                self.ended &= !value;
                for (index, timer) in self.timers.iter_mut().enumerate() {
                    if value >> index & 1 != 0 {
                        timer.seen = timer.overflows(now);
                    }
                }
                Ok(())
            }
            CONF => {
                self.conf = value & APB_CLK_SEL;
                Ok(())
            }
            _ => return None,
        };
        Some(stored.and_then(|()| self.check()))
    }

    fn write_channel(
        &mut self,
        now: Tick,
        index: usize,
        offset: u32,
        value: u32,
    ) -> Result<(), Refused> {
        let high_speed = index < 8;
        let before = self.timers[self.timer_of(index)].overflows(now);
        let channel = &mut self.channels[index];
        if let Change::Runs(_, fade) = channel.change
            && fade.step != 0
            && offset != CONF0
        {
            return refused("a change to a fade that still runs");
        }
        match offset {
            CONF0 => {
                let clock = if index == 0 { CLK_EN } else { 0 };
                channel.conf0 = value & (clock | IDLE_LV | SIG_OUT_EN | TIMER_SEL);
                if value & PARA_UP != 0 && !high_speed {
                    channel.offered = channel.stored;
                }
                // A change keeps the overflows it has left on a timer chosen since.
                let after = self.timers[self.timer_of(index)].overflows(now);
                let moved = after as i64 - before as i64;
                let channel = &mut self.channels[index];
                match &mut channel.change {
                    Change::None => {}
                    change @ Change::Asked => {
                        if value & PARA_UP != 0 {
                            *change = Change::Waits(after + 1);
                        }
                    }
                    Change::Waits(at) => *at = (*at as i64 + moved) as u64,
                    Change::Runs(at, _) => *at += moved,
                }
            }
            HPOINT | DUTY => {
                let at = usize::from(offset == DUTY);
                let kept = if at == 0 { 0x000f_ffff } else { 0x01ff_ffff };
                if offset == DUTY && value & 0xf != 0 {
                    return refused("a duty with a fraction of a count");
                }
                channel.stored[at] = value & kept;
                if high_speed {
                    channel.offered = channel.stored;
                }
            }
            CONF1 => {
                channel.conf1 = value & !DUTY_START;
                let starts = value & DUTY_START != 0;
                // A bit that is still set stays set, as in the store of another field.
                match channel.change {
                    Change::None if starts && high_speed => {
                        channel.change = Change::Waits(before + 1);
                    }
                    Change::None if starts => channel.change = Change::Asked,
                    Change::None => {}
                    _ if starts => {}
                    _ => return refused("a duty change called off before it is done"),
                }
            }
            _ => {
                return Err(Refused::Register(
                    PART,
                    BASE + index as u32 * CHANNEL + offset,
                ));
            }
        }
        Ok(())
    }

    fn write_timer(&mut self, now: Tick, index: usize, value: u32) {
        let clock = self.clock(value);
        let timer = &mut self.timers[index];
        if index < 4 || value & LOW_SPEED_PARA_UP != 0 {
            timer.wanted = Rate {
                clock,
                divider: (value >> DIV_SHIFT & DIV_MASK).into(),
                bits: value & DUTY_RES,
            };
            timer.turn = timer.overflows(now) + 1;
        }
        if (timer.conf | value) & RST != 0 {
            timer.reset(now);
        } else if (timer.conf ^ value) & PAUSE != 0 {
            timer.anchor(now);
        }
        timer.conf = value & !LOW_SPEED_PARA_UP;
    }

    /// What a timer that counts, or a channel on one, may not be set to.
    fn check(&self) -> Result<(), Refused> {
        for (index, timer) in self.timers.iter().enumerate() {
            if !timer.counts() {
                continue;
            }
            if index >= 4 && timer.conf & TICK_SEL != 0 && self.conf & APB_CLK_SEL == 0 {
                return refused("a timer on the 8 MHz oscillator");
            }
            for rate in [timer.rate, timer.wanted] {
                if rate.divider < 256 {
                    return refused("a divider below 1");
                }
                if !(1..=MAX_BITS).contains(&rate.bits) {
                    return refused("a resolution outside 1 to 20 bits");
                }
            }
        }
        for (index, channel) in self.channels.iter().enumerate() {
            let timer = &self.timers[self.timer_of(index)];
            let (hpoint, fade) = match channel.change {
                Change::None => (channel.hpoint, None),
                Change::Asked => (
                    channel.stored[0],
                    Some(Fade::new(channel.stored[1] >> 4, channel.conf1)),
                ),
                Change::Waits(_) => (channel.offered[0], Some(channel.fade())),
                Change::Runs(_, fade) => (channel.hpoint, Some(fade)),
            };
            if let Some(fade) = fade {
                if fade.count == 0 || fade.cycle == 0 {
                    return refused("a fade of no steps");
                }
                let last = i64::from(fade.from) + fade.step * fade.count as i64;
                if !(0..1 << 21).contains(&last) {
                    return refused("a fade past the ends of the duty");
                }
            }
            if channel.conf0 & SIG_OUT_EN == 0 || !timer.counts() {
                continue;
            }
            let period = 1i64 << timer.wanted.bits;
            let first: i64 = fade.map_or(channel.duty, |fade| fade.from).into();
            let last = fade.map_or(first, |fade| first + fade.step * fade.count as i64);
            let most = first.max(last);
            if timer.wanted.bits == MAX_BITS && most >= period {
                return refused("a duty of 100% at 20 bits");
            }
            if hpoint != 0 && i64::from(hpoint) + most > period {
                return refused("a pulse that runs past the end of its period");
            }
            if fade.is_some_and(|fade| fade.step == -1 && first == period) {
                return refused("a fade down from 100% in steps of 1");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCKS: Clocks = Clocks {
        apb: 6,
        ref_tick: 480,
    };

    fn write(ledc: &mut Ledc, at: u64, offset: u32, value: u32) {
        ledc.write(Tick(at), offset, value).unwrap().unwrap();
    }

    fn timer(index: u32, clock: u32, divider: u32, bits: u32) -> (u32, u32) {
        let update = if index < 4 { 0 } else { LOW_SPEED_PARA_UP };
        let value = clock | divider << DIV_SHIFT | bits | update;
        (TIMER + 8 * index, value)
    }

    /// Starts `timer` at tick 0, and channel `index` on it with `duty` from its next overflow.
    fn start(ledc: &mut Ledc, index: u32, at: (u32, u32), duty: u32) {
        write(ledc, 0, CONF, APB_CLK_SEL);
        write(ledc, 0, at.0, at.1 | RST);
        write(ledc, 0, at.0, at.1);
        set(ledc, 0, index, (at.0 - TIMER) / 8 % 4, duty);
    }

    fn set(ledc: &mut Ledc, at: u64, index: u32, timer: u32, duty: u32) {
        let channel = index * CHANNEL;
        write(ledc, at, channel + DUTY, duty << 4);
        write(
            ledc,
            at,
            channel + CONF1,
            DUTY_START | DUTY_INC | 1 << 20 | 1 << 10,
        );
        let update = if index < 8 { 0 } else { PARA_UP };
        write(ledc, at, channel + CONF0, SIG_OUT_EN | update | timer);
    }

    /// The edges of channel `index` from `from` through `end`.
    fn edges(ledc: &mut Ledc, index: usize, from: u64, end: u64) -> Vec<(u64, bool)> {
        ledc.settle(Tick(from));
        let mut level = ledc.level(index, Tick(from));
        let mut edges = Vec::new();
        let mut at = Tick(from);
        while let Some(next) = ledc.next(at, 1 << index).filter(|next| next.0 <= end) {
            assert!(next > at, "{next:?} after {at:?}");
            at = next;
            ledc.settle(at);
            let now = ledc.level(index, at);
            if now != level {
                edges.push((at.0, now));
                level = now;
            }
        }
        edges
    }

    #[test]
    fn a_channel_follows_the_manuals_formula() {
        for (index, base) in [(0, 0), (9, 4)] {
            let mut ledc = Ledc::new(CLOCKS);
            // 80 MHz / (2.5 * 2^4) is 2 MHz: a count of 15 ticks, on a clock's edge.
            start(&mut ledc, index, timer(base + 1, TICK_SEL, 0x280, 4), 5);
            let found = edges(&mut ledc, index as usize, 0, 600);
            let wanted = [(240, true), (312, false), (480, true), (552, false)];
            assert_eq!(found, wanted, "channel {index}");
            assert_eq!(ledc.read(Tick(600), index * CHANNEL + DUTY_R), Some(5 << 4));
        }
    }

    #[test]
    fn a_duty_changes_at_the_overflow_and_0_and_100_percent_have_no_edges() {
        let mut ledc = Ledc::new(CLOCKS);
        start(&mut ledc, 0, timer(0, TICK_SEL, 0x100, 8), 128);
        // One period is 1536 ticks. The change falls inside the high part of the third.
        assert_eq!(edges(&mut ledc, 0, 0, 3200).len(), 3);
        set(&mut ledc, 3200, 0, 0, 64);
        assert_eq!(
            edges(&mut ledc, 0, 3200, 5000),
            [(3840, false), (4608, true), (4992, false)]
        );
        // The last change ends an overflow after it was taken, and a store before that loses.
        set(&mut ledc, 5000, 0, 0, 7);
        assert_eq!(
            edges(&mut ledc, 0, 5000, 6600),
            [(6144, true), (6528, false)]
        );
        set(&mut ledc, 6600, 0, 0, 256);
        assert_eq!(edges(&mut ledc, 0, 6600, 20_000), [(7680, true)]);
        set(&mut ledc, 20_000, 0, 0, 0);
        assert_eq!(edges(&mut ledc, 0, 20_000, 40_000), [(21_504, false)]);
        assert_eq!(ledc.next(Tick(40_000), 1), None, "nothing left to watch");
    }

    #[test]
    fn a_fade_steps_and_raises_its_interrupt_at_the_end() {
        let mut ledc = Ledc::new(CLOCKS);
        start(&mut ledc, 2, timer(0, TICK_SEL, 0x100, 4), 2);
        ledc.settle(Tick(96 * 4));
        write(&mut ledc, 96 * 4, INT_CLR, !0);
        write(&mut ledc, 96 * 4, INT_ENA, 1 << 10);
        // Three steps of 4, two periods each, from the overflow at 5 periods.
        let conf1 = DUTY_START | DUTY_INC | 3 << 20 | 2 << 10 | 4;
        write(&mut ledc, 96 * 4, 2 * CHANNEL + CONF1, conf1);
        let duty = |ledc: &mut Ledc, period: u64| {
            ledc.settle(Tick(96 * period));
            ledc.read(Tick(96 * period), 2 * CHANNEL + DUTY_R).unwrap() >> 4
        };
        let mut steps = ledc.clone();
        let duties = [5, 6, 7, 8, 9, 10, 11].map(|period| duty(&mut steps, period));
        assert_eq!(duties, [2, 2, 6, 6, 10, 10, 14]);
        assert_eq!(ledc.next(Tick(96 * 4), 0), Some(Tick(96 * 11)));
        let busy = |ledc: &Ledc| ledc.read(Tick(0), 2 * CHANNEL + CONF1).unwrap() & DUTY_START;
        assert!(busy(&ledc) != 0 && busy(&steps) == 0);
        assert!(steps.interrupt(Tick(96 * 11)));
        ledc.settle(Tick(96 * 6));
        let change = ledc.write(Tick(96 * 6), 2 * CHANNEL + DUTY, 0).unwrap();
        assert!(change.unwrap_err().to_string().contains("still runs"));
    }

    #[test]
    fn a_new_rate_waits_for_the_overflow_and_a_reset_does_not() {
        let mut ledc = Ledc::new(CLOCKS);
        start(&mut ledc, 0, timer(0, TICK_SEL, 0x100, 4), 8);
        let (at, slow) = timer(0, 0, 0x100, 4);
        write(&mut ledc, 100, at, slow);
        let found = edges(&mut ledc, 0, 100, 10_000);
        // The period that began at 96 runs out on the old clock.
        assert_eq!(
            found,
            [(144, false), (192, true), (4032, false), (7872, true)]
        );
        write(&mut ledc, 10_000, at, slow | RST);
        assert_eq!(ledc.read(Tick(12_000), at + 4), Some(0));
        write(&mut ledc, 12_000, at, slow);
        assert_eq!(edges(&mut ledc, 0, 12_000, 16_000), [(15_840, false)]);
        write(&mut ledc, 16_000, at, slow | PAUSE);
        assert_eq!(ledc.read(Tick(90_000), at + 4), Some(8));
        write(&mut ledc, 90_000, at, slow);
        assert_eq!(edges(&mut ledc, 0, 90_000, 94_000), [(93_840, true)]);
    }

    #[test]
    fn a_low_speed_channel_and_timer_wait_for_their_update_bit() {
        let mut ledc = Ledc::new(CLOCKS);
        start(&mut ledc, 8, timer(4, TICK_SEL, 0x100, 4), 8);
        ledc.settle(Tick(300));
        write(&mut ledc, 300, 8 * CHANNEL + DUTY, 4 << 4);
        let conf1 = DUTY_START | 1 << 20 | 1 << 10;
        write(&mut ledc, 300, 8 * CHANNEL + CONF1, conf1);
        write(&mut ledc, 300, 8 * CHANNEL + CONF1, conf1);
        let (at, slow) = timer(4, 0, 0x100, 4);
        write(&mut ledc, 300, at, slow & !LOW_SPEED_PARA_UP);
        let same = edges(&mut ledc.clone(), 8, 300, 440);
        assert_eq!(same, [(336, false), (384, true), (432, false)]);
        write(&mut ledc, 300, 8 * CHANNEL + CONF0, SIG_OUT_EN | PARA_UP);
        assert_eq!(
            edges(&mut ledc, 8, 300, 420),
            [(336, false), (384, true), (408, false)]
        );
    }

    #[test]
    fn a_timer_raises_its_overflow() {
        let mut ledc = Ledc::new(CLOCKS);
        start(&mut ledc, 0, timer(3, TICK_SEL, 0x100, 4), 8);
        write(&mut ledc, 0, INT_ENA, 1 << 3);
        assert_eq!(ledc.next(Tick(10), 0), Some(Tick(96)));
        assert!(!ledc.interrupt(Tick(95)) && ledc.interrupt(Tick(96)));
        assert_eq!(ledc.next(Tick(96), 0), None);
        write(&mut ledc, 100, INT_CLR, 1 << 3);
        assert_eq!(ledc.read(Tick(100), INT_RAW), Some(0));
        assert_eq!(ledc.next(Tick(100), 0), Some(Tick(192)));
    }

    #[test]
    fn what_the_model_does_not_run_is_named() {
        let refusal = |writes: &[(u32, u32)]| {
            let mut ledc = Ledc::new(CLOCKS);
            start(&mut ledc, 0, timer(0, TICK_SEL, 0x100, 20), 8);
            let last = (writes.iter())
                .filter_map(|&(offset, value)| ledc.write(Tick(0), offset, value).unwrap().err());
            last.last().unwrap().to_string()
        };
        let slow = timer(4, TICK_SEL, 0x100, 4);
        for (writes, what) in [
            (&[(CONF, 0), slow][..], "the 8 MHz oscillator"),
            (&[(DUTY, 1)][..], "a fraction of a count"),
            (&[timer(1, 0, 0xff, 4)][..], "a divider below 1"),
            (&[timer(1, 0, 0x100, 21)][..], "20 bits"),
            (
                &[(DUTY, 1 << 24), (CONF1, DUTY_START | 1 << 20 | 1 << 10)][..],
                "100% at 20 bits",
            ),
            (&[(CONF1, DUTY_START)][..], "a fade of no steps"),
            (
                &[(CONF1, DUTY_START | 1 << 20 | 1 << 10 | 9)][..],
                "past the ends",
            ),
        ] {
            assert!(refusal(writes).contains(what), "{what}");
        }
    }
}
