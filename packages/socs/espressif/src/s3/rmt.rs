//! RMT transmit, channel 0, from its own 48-word block of `RMTMEM`.
//!
//! The channel clock is APB divided by `SCLK_DIV_NUM + 1` and then by `DIV_CNT`, and `DIV_CNT`
//! of 0 counts as 256. A store that sets `TX_START` on an idle channel snapshots that divider,
//! `IDLE_OUT_LV`, `TX_LIM` and the netted pads carrying signal 81, and starts at that store.
//! Each entry reads its word when the entry starts, so a word stored after that read is not
//! the one sent. A transmission to pads that take it whole is a [`Train`], and its pads drive the
//! idle level all along. Any other moves its pads as each entry says, and leaves them at the idle
//! level.
//!
//! `TX_THR` sets as raw each time `TX_LIM` more entries have been sent, and `TX_END` sets when
//! an entry's duration is 0. Source 40 is high while `INT_ST` of channel 0 has a bit set.
//! IDF v5.5.5, `soc/esp32s3/register/soc/rmt_reg.h`.

use std::collections::VecDeque;

use orbe_model::Pulses;

use super::clock::{TICK_HZ, Tick};

/// TX channel 0's output in the GPIO matrix.
pub(crate) const SIGNAL: u16 = 81;

const MEM: u32 = 0x800;
const MEM_WORDS: usize = 384;
const BLOCK_WORDS: usize = 48;
/// Entries with no zero duration. The transmission ends the run here.
const ENTRY_LIMIT: u32 = 65_536;

/// [`Pulses::LONG_PS`] in ticks.
const LONG: u64 = Pulses::LONG_PS / 1_000_000 * (TICK_HZ / 1_000_000);

const CH0CONF0: u32 = 0x20;
const CH_CONF_LAST: u32 = 0x2c;
const INT_RAW: u32 = 0x70;
const INT_ST: u32 = 0x74;
const INT_ENA: u32 = 0x78;
const INT_CLR: u32 = 0x7c;
const CH0_TX_LIM: u32 = 0xa0;
const SYS_CONF: u32 = 0xc0;
const TX_SIM: u32 = 0xc4;
const REF_CNT_RST: u32 = 0xc8;

const TX_START: u32 = 1 << 0;
const TX_CONTI: u32 = 1 << 3;
const MEM_TX_WRAP: u32 = 1 << 4;
const IDLE_OUT_LV: u32 = 1 << 5;
const IDLE_OUT_EN: u32 = 1 << 6;
const TX_STOP: u32 = 1 << 7;
const CONF_WT: u32 = TX_START | 1 << 1 | 1 << 2 | 1 << 23 | 1 << 24 | 1 << 25;
const CONF_KEPT: u32 = 0x007f_ff78;
const DMA_ACCESS: u32 = 1 << 25;

const TX_END_BIT: u32 = 1 << 0;
const TX_THR_BIT: u32 = 1 << 8;
const CH0_INT: u32 = TX_END_BIT | 1 << 4 | TX_THR_BIT | 1 << 12;

const APB_FIFO_MASK: u32 = 1 << 0;
const MEM_FORCE_PD: u32 = 1 << 2;
const SCLK_ACTIVE: u32 = 1 << 26;
const TX_SIM_EN: u32 = 1 << 4;
const RX_EN: u32 = 1 << 0;

const CONF_RESET: u32 = 0x0071_0200;
const RX_CONF0_RESET: u32 = 0x317f_ff02;
const RX_CONF1_RESET: u32 = 0x0000_01e8;
const LIM_RESET: u32 = 0x0000_0080;
const SYS_RESET: u32 = 0x0500_0010;
const LIM_KEPT: u32 = 0x002f_ffff;
const SYS_KEPT: u32 = 0x87ff_ffff;

/// One finished transmission on a single pad, or a part of one that [`Pulses::splits`] ends: the
/// idle level, then each half-entry's level and its duration in picoseconds. A duration of 0 is
/// never present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Train {
    pub start: Tick,
    pub end: Tick,
    pub idle: bool,
    pub pad: u8,
    pub pulses: Vec<(bool, u64)>,
}

/// The part of a transmission still running at a cut: the pulses whose entries had started,
/// on the pads that carried the channel when it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flight {
    pub start: Tick,
    pub idle: bool,
    pub pads: Vec<u8>,
    pub pulses: Vec<(bool, u64)>,
}

/// A pad the matrix routes to signal 81.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Route {
    pub pad: u8,
    pub netted: bool,
    pub inverted: bool,
    /// Its line takes a transmission whole.
    pub whole: bool,
}

#[derive(Clone, Debug)]
struct Live {
    /// It ends as a train, and moves no pad.
    whole: bool,
    start: Tick,
    period: u64,
    idle: bool,
    tx_lim: u32,
    pads: Vec<u8>,
    word: usize,
    since: u32,
    begun: u32,
    /// The entries it may begin: [`ENTRY_LIMIT`], or fewer once nothing feeds it.
    limit: u32,
    /// The last entry's second half was zero. `cursor` is its end, and no further word is read.
    closed: bool,
    cursor: Tick,
    pulses: Vec<(bool, u64)>,
    starts: Vec<Tick>,
    /// The level it sends and the tick that began.
    level: (bool, Tick),
    /// The last of `pulses` opens a train of its own once it starts.
    splits: bool,
}

#[derive(Clone, Debug)]
struct Done {
    start: Tick,
    end: Tick,
    idle: bool,
    pads: Vec<u8>,
    pulses: Vec<(bool, u64)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Rmt {
    /// Kept words, indexed by `offset / 4` for `0x00..=0xcc`.
    words: [u32; 0x34],
    mem: [u32; MEM_WORDS],
    live: Option<Live>,
    done: Vec<Done>,
    /// The moves of its pads not taken yet, the last of a transmission to the idle level, `None`.
    edges: VecDeque<(Tick, Option<bool>)>,
    /// The level of a transmission that moves its pads, by the last move taken.
    sent: Option<bool>,
    /// Raw bits that rise at this tick. The channel is still sending until then.
    pending: Option<(Tick, u32)>,
    /// Set when a transmission passes [`ENTRY_LIMIT`] with no end word.
    refused: Option<(Tick, &'static str)>,
}

impl Rmt {
    pub(crate) fn new() -> Rmt {
        let mut rmt = Rmt {
            words: [0; 0x34],
            mem: [0; MEM_WORDS],
            live: None,
            done: Vec::new(),
            edges: VecDeque::new(),
            sent: None,
            pending: None,
            refused: None,
        };
        for offset in (0..0xd0).step_by(4) {
            if let Some(word) = reset_word(offset) {
                rmt.words[(offset / 4) as usize] = word;
            }
        }
        rmt
    }

    /// Whether an access at `offset` in the block is the APB FIFO.
    pub(crate) fn fifo(offset: u32) -> bool {
        offset <= 0x1c
    }

    /// A channel 0 `TX_START` is the store that reads which pads carry signal 81.
    pub(crate) fn wants_routes(offset: u32, value: u32) -> bool {
        offset == CH0CONF0 && value & TX_START != 0
    }

    pub(crate) fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        self.settle(now);
        self.word_at(offset)
    }

    /// Stores `value` at `offset`. `Err` refuses before any write. `Ok(true)` started a
    /// transmission.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        apb: u64,
        routes: &[Route],
    ) -> Result<bool, &'static str> {
        self.settle(now);
        if let Some(index) = mem_index(offset) {
            self.mem[index] = value;
            return Ok(false);
        }
        if reset_word(offset).is_none() {
            return Ok(false);
        }
        if let Some(reason) = self.refusal(offset, value, routes) {
            return Err(reason);
        }
        let started = self.store(now, offset, value, apb, routes);
        Ok(started)
    }

    /// Source 40's level at `now`: high while channel 0's `INT_ST` has a bit set.
    pub(crate) fn line(&mut self, now: Tick) -> bool {
        if !self.busy() {
            return self.line_high();
        }
        self.settle(now);
        self.line_high()
    }

    /// The level signal 81 drives: what a transmission that moves its pads sends, and otherwise
    /// `IDLE_OUT_LV` while `IDLE_OUT_EN` is set, and low.
    pub(crate) fn level(&self) -> bool {
        let conf = self.words[(CH0CONF0 / 4) as usize];
        self.sent
            .unwrap_or(conf & IDLE_OUT_EN != 0 && conf & IDLE_OUT_LV != 0)
    }

    /// The tick of the next move of its pads, or of the entry that says when that is.
    pub(crate) fn next_edge(&self) -> Option<Tick> {
        let live = self.live.as_ref().filter(|live| !live.whole);
        let queued = self.edges.front().map(|&(at, _)| at);
        queued.or(live.map(|live| live.cursor))
    }

    /// Takes the moves of its pads through `at`.
    pub(crate) fn take_edges(&mut self, at: Tick) {
        self.settle(at);
        while let Some((_, level)) = self.edges.pop_front_if(|edge| edge.0 <= at) {
            self.sent = level;
        }
    }

    /// Whether channel 0 is still sending at `now`. A transmission whose end is `now` is idle.
    pub(crate) fn sending(&mut self, now: Tick) -> bool {
        self.settle(now);
        self.live.is_some() || self.pending.is_some()
    }

    /// The tick the interrupt line next rises, if a threshold or the end will raise it.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        if self.line_high() {
            return None;
        }
        let pending = self.pending_rise();
        let walked = self.live.as_ref().and_then(|live| self.walk(live, true));
        pending.into_iter().chain(walked).min()
    }

    /// The next tick the run must stop for: a line rise, the end, or the entry limit.
    pub(crate) fn upcoming(&self) -> Option<Tick> {
        let pending = self.pending.map(|(at, _)| at);
        let walked = self.live.as_ref().and_then(|live| self.walk(live, false));
        pending.into_iter().chain(walked).min()
    }

    /// The first tick at which a settle walks on, raises a bit or ends a train.
    pub(crate) fn moves(&self) -> Option<Tick> {
        let pending = self.pending.map(|(at, _)| at);
        let live = self.live.as_ref();
        // The last pulse can open a train of its own, and it starts before the cursor.
        let split = live.filter(|live| live.splits);
        let split = split.and_then(|live| live.starts.last().copied());
        let cursor = live.map(|live| live.cursor);
        pending.into_iter().chain(split).chain(cursor).min()
    }

    /// Brings the channel to `now`. Every store to a peripheral asks, mostly with nothing sending.
    #[inline]
    pub(crate) fn settle(&mut self, now: Tick) {
        if self.busy() {
            self.send(now);
        }
    }

    #[inline(never)]
    fn send(&mut self, now: Tick) {
        self.apply(now);
        let Some(mut live) = self.live.take() else {
            return;
        };
        self.split(&mut live, now);
        if live.closed {
            if live.cursor <= now {
                let end = live.cursor;
                self.finish(live, end);
            } else {
                self.live = Some(live);
            }
            return;
        }
        while live.cursor <= now {
            if live.begun == live.limit {
                let end = live.cursor;
                if live.limit == ENTRY_LIMIT {
                    self.refused = Some((end, "no_end"));
                } else {
                    self.finish(live, end);
                }
                return;
            }
            let word = self.mem[live.word];
            let (d0, _, d1, _) = halves(word);
            if d0 == 0 {
                self.raw_set(TX_END_BIT);
                let end = live.cursor;
                self.finish(live, end);
                return;
            }
            let (half, start) = (2 * live.word, live.cursor);
            self.push(&mut live, half, start, now);
            let end0 = add(live.cursor, d0, live.period);
            if d1 == 0 {
                self.count_entry(&mut live, end0, now);
                self.rise(now, end0, TX_END_BIT);
                if end0 <= now {
                    self.finish(live, end0);
                    return;
                }
                live.cursor = end0;
                live.closed = true;
                self.live = Some(live);
                return;
            }
            self.push(&mut live, half + 1, end0, now);
            let end1 = add(end0, d1, live.period);
            live.word = (live.word + 1) % BLOCK_WORDS;
            live.cursor = end1;
            self.count_entry(&mut live, end1, now);
        }
        self.live = Some(live);
    }

    /// Ends the transmission at `end`.
    fn finish(&mut self, live: Live, end: Tick) {
        if !live.whole {
            self.edges.push_back((end, None));
        } else if !live.pulses.is_empty() {
            self.done.push(done_from(live, end));
        }
    }

    /// Whether a program still `feeds` the channel from `now` on. One that nothing feeds sends
    /// each word it holds once more, and then ends. On the board it repeats them until a program
    /// resets RMT, which an LED strip takes as one frame.
    pub(crate) fn feed(&mut self, now: Tick, feeds: bool) {
        self.settle(now);
        if let Some(live) = &mut self.live {
            let more = live.begun + BLOCK_WORDS as u32;
            live.limit = if feeds {
                ENTRY_LIMIT
            } else {
                live.limit.min(more)
            };
        }
    }

    /// The refusal a transmission hit, once.
    pub(crate) fn take_refused(&mut self) -> Option<(Tick, &'static str)> {
        self.refused.take()
    }

    /// Finished transmissions, in the order they started. One entry per pad.
    pub(crate) fn drain(&mut self) -> Vec<Train> {
        let done = std::mem::take(&mut self.done);
        done.into_iter().flat_map(expand).collect()
    }

    /// A transmission that started by `at` and has not ended by then. The caller has already
    /// settled through `at`.
    pub(crate) fn covers(&self, at: Tick) -> bool {
        let open = |start: Tick, end: Tick| start <= at && end > at;
        self.live
            .as_ref()
            .is_some_and(|live| live.whole && open(live.start, live.cursor))
            || self.done.iter().any(|done| open(done.start, done.end))
    }

    /// Pulses that had started by `at` of the transmission still running then.
    pub(crate) fn flight(&self, at: Tick) -> Option<Flight> {
        let live = self.live.as_ref().filter(|live| live.whole)?;
        if live.start > at {
            return None;
        }
        let pulses = live
            .pulses
            .iter()
            .zip(&live.starts)
            .take_while(|(_, start)| **start <= at)
            .map(|(pulse, _)| *pulse)
            .collect();
        Some(Flight {
            start: live.start,
            idle: live.idle,
            pads: live.pads.clone(),
            pulses,
        })
    }

    fn refusal(&self, offset: u32, value: u32, routes: &[Route]) -> Option<&'static str> {
        if offset == CH0CONF0 && self.busy() && value & TX_STOP != 0 {
            return Some("stop_while_sending");
        }
        if offset == CH0CONF0 && self.busy() && value & TX_START != 0 {
            return Some("start_while_sending");
        }
        if (CH0CONF0..=CH_CONF_LAST).contains(&offset)
            && offset != CH0CONF0
            && value & (TX_START | IDLE_OUT_EN) != 0
        {
            return Some("channel");
        }
        if offset == CH0CONF0 && value & TX_START != 0 {
            return self.start_refusal(value, routes);
        }
        if (CH0CONF0..=CH_CONF_LAST).contains(&offset) && value & DMA_ACCESS != 0 {
            return Some("dma");
        }
        if offset == TX_SIM && value & TX_SIM_EN != 0 {
            return Some("sync");
        }
        if is_rx_conf1(offset) && value & RX_EN != 0 {
            return Some("rx");
        }
        None
    }

    fn start_refusal(&self, value: u32, routes: &[Route]) -> Option<&'static str> {
        let sys = self.words[(SYS_CONF / 4) as usize];
        if sys & APB_FIFO_MASK == 0 {
            return Some("fifo");
        }
        if sys & MEM_FORCE_PD != 0 {
            return Some("power_down");
        }
        if (sys >> 24) & 0x3 != 1 {
            return Some("clock_source");
        }
        if sys & SCLK_ACTIVE == 0 {
            return Some("sclk_active");
        }
        if (sys >> 12) & 0x3f != 0 {
            return Some("fractional_divider");
        }
        if (value >> 16) & 0xf != 1 {
            return Some("mem_size");
        }
        if value & (1 << 21) != 0 {
            return Some("carrier");
        }
        if value & TX_CONTI != 0 {
            return Some("loop");
        }
        if value & MEM_TX_WRAP == 0 {
            return Some("no_wrap");
        }
        if value & IDLE_OUT_EN == 0 {
            return Some("idle_out");
        }
        if whole(routes) && routes.iter().any(|route| route.inverted) {
            return Some("inverted");
        }
        None
    }

    /// Applies a store that has already passed [`Self::refusal`].
    fn store(&mut self, now: Tick, offset: u32, value: u32, apb: u64, routes: &[Route]) -> bool {
        match offset {
            INT_ST => {}
            INT_CLR => self.words[(INT_RAW / 4) as usize] &= !value,
            INT_RAW => self.words[(INT_RAW / 4) as usize] &= !value,
            REF_CNT_RST => {}
            CH0CONF0 => {
                let start = value & TX_START != 0 && self.live.is_none();
                self.words[(offset / 4) as usize] = value & CONF_KEPT;
                if start {
                    self.begin(now, value, apb, routes);
                    return true;
                }
            }
            offset if (CH0CONF0..=CH_CONF_LAST).contains(&offset) => {
                self.words[(offset / 4) as usize] = value & CONF_KEPT;
            }
            CH0_TX_LIM..=0xac => {
                self.words[(offset / 4) as usize] = value & LIM_KEPT;
            }
            SYS_CONF => self.words[(offset / 4) as usize] = value & SYS_KEPT,
            TX_SIM => self.words[(offset / 4) as usize] = value & 0x1f & !TX_SIM_EN,
            _ => self.words[(offset / 4) as usize] = value,
        }
        false
    }

    fn begin(&mut self, now: Tick, conf: u32, apb: u64, routes: &[Route]) {
        let sys = self.words[(SYS_CONF / 4) as usize];
        let div = (conf >> 8) & 0xff;
        let div = if div == 0 { 256 } else { u64::from(div) };
        let integral = u64::from((sys >> 4) & 0xff) + 1;
        let lim = self.words[(CH0_TX_LIM / 4) as usize] & 0x1ff;
        self.live = Some(Live {
            whole: whole(routes),
            start: now,
            period: integral * div * apb,
            idle: conf & IDLE_OUT_LV != 0,
            tx_lim: lim,
            pads: routes
                .iter()
                .filter(|route| route.netted)
                .map(|route| route.pad)
                .collect(),
            word: 0,
            since: 0,
            begun: 0,
            limit: ENTRY_LIMIT,
            closed: false,
            cursor: now,
            pulses: Vec::new(),
            starts: Vec::new(),
            level: (conf & IDLE_OUT_LV != 0, now),
            splits: false,
        });
        self.settle(now);
    }

    /// The duration and the level of half-entry `half`, counted from the start of its block.
    fn half(&self, half: usize) -> (u32, bool) {
        let entry = self.mem[half / 2 % BLOCK_WORDS] >> (16 * (half % 2));
        (entry & 0x7fff, entry & 1 << 15 != 0)
    }

    /// Whether half-entry `half`, which starts at `at`, opens a train of its own after `was`, the
    /// level before it and the tick that began.
    fn opens(&self, live: &Live, was: (bool, Tick), half: usize, at: Tick) -> bool {
        let (_, level) = self.half(half);
        if level == was.0 {
            return false;
        }
        let lasts = || {
            let ahead = (half..half + 2 * BLOCK_WORDS).map(|half| self.half(half));
            let same = ahead.take_while(|&(ticks, next)| ticks != 0 && next == level);
            let ticks: u64 = same.map(|(ticks, _)| u64::from(ticks)).sum();
            ticks * live.period >= LONG
        };
        Pulses::splits(live.idle, at.0 - was.1.0 >= LONG, level, lasts)
    }

    /// Sends half-entry `half` from `at`.
    fn push(&mut self, live: &mut Live, half: usize, at: Tick, now: Tick) {
        if !live.whole {
            let (_, level) = self.half(half);
            if level != live.level.0 {
                live.level = (level, at);
                self.edges.push_back((at, Some(level)));
            }
            return;
        }
        live.splits = self.opens(live, live.level, half, at);
        let (ticks, level) = self.half(half);
        if level != live.level.0 {
            live.level = (level, at);
        }
        live.pulses.push((level, picoseconds(ticks, live.period)));
        live.starts.push(at);
        self.split(live, now);
    }

    /// Ends the train before the last pulse, once that pulse has started and opens its own.
    fn split(&mut self, live: &mut Live, now: Tick) {
        let Some(&at) = live.starts.last().filter(|&&at| live.splits && at <= now) else {
            return;
        };
        live.splits = false;
        let opens = live.pulses.split_off(live.pulses.len() - 1);
        self.done.push(Done {
            start: live.start,
            end: at,
            idle: opens[0].0,
            pads: live.pads.clone(),
            pulses: std::mem::replace(&mut live.pulses, opens),
        });
        live.start = at;
        live.starts = vec![at];
    }

    fn count_entry(&mut self, live: &mut Live, at: Tick, now: Tick) {
        live.begun += 1;
        live.since += 1;
        if live.since == live.tx_lim {
            self.rise(now, at, TX_THR_BIT);
            live.since = 0;
        }
    }

    fn busy(&self) -> bool {
        self.live.is_some() || self.pending.is_some()
    }

    /// No channel is sending, and neither a finished train nor a refusal is waiting.
    /// `settle` then changes nothing, and `drain` and `take_refused` return nothing.
    pub(crate) fn quiet(&self) -> bool {
        !self.busy() && self.done.is_empty() && self.refused.is_none() && self.edges.is_empty()
    }

    /// Sets `bit` at `at`. A bit whose tick is still ahead waits, so a poll before it sees the
    /// line low.
    fn rise(&mut self, now: Tick, at: Tick, bit: u32) {
        if at <= now {
            self.raw_set(bit);
            return;
        }
        self.pending = Some(match self.pending {
            Some((tick, bits)) => {
                debug_assert_eq!(tick, at, "one transmission has one future edge");
                (tick, bits | bit)
            }
            None => (at, bit),
        });
    }

    fn apply(&mut self, now: Tick) {
        if let Some((at, bits)) = self.pending
            && at <= now
        {
            self.raw_set(bits);
            self.pending = None;
        }
    }

    /// The pending edge, when its enable would raise a low line.
    fn pending_rise(&self) -> Option<Tick> {
        let (at, bits) = self.pending?;
        let ena = self.words[(INT_ENA / 4) as usize];
        let raw = self.words[(INT_RAW / 4) as usize];
        ((ena & !raw & bits & CH0_INT) != 0).then_some(at)
    }

    fn raw_set(&mut self, bit: u32) {
        self.words[(INT_RAW / 4) as usize] |= bit;
    }

    fn word_at(&self, offset: u32) -> Option<u32> {
        if let Some(index) = mem_index(offset) {
            return Some(self.mem[index]);
        }
        if offset == INT_ST {
            return Some(self.words[(INT_RAW / 4) as usize] & self.words[(INT_ENA / 4) as usize]);
        }
        if offset == INT_CLR || offset == REF_CNT_RST {
            return Some(0);
        }
        if offset == INT_RAW {
            return Some(self.words[(INT_RAW / 4) as usize]);
        }
        reset_word(offset).map(|_| {
            let word = self.words[(offset / 4) as usize];
            if (CH0CONF0..=CH_CONF_LAST).contains(&offset) {
                word & !CONF_WT
            } else {
                word
            }
        })
    }

    fn line_high(&self) -> bool {
        self.words[(INT_RAW / 4) as usize] & self.words[(INT_ENA / 4) as usize] & CH0_INT != 0
    }

    /// The earliest tick that matters. With `rise`, only a tick that raises a low line.
    fn walk(&self, live: &Live, rise: bool) -> Option<Tick> {
        if !rise && live.splits {
            return live.starts.last().copied();
        }
        if live.closed {
            return (!rise).then_some(live.cursor);
        }
        let mut word = live.word;
        let mut since = live.since;
        let mut begun = live.begun;
        let mut cursor = live.cursor;
        let mut level = live.level;
        let ena = self.words[(INT_ENA / 4) as usize];
        let mut raw = self.words[(INT_RAW / 4) as usize];
        let rises = |raw: u32, bit: u32| ena & bit != 0 && raw & bit == 0;
        loop {
            if begun == live.limit {
                return (!rise).then_some(cursor);
            }
            let (d0, _, d1, _) = halves(self.mem[word]);
            if d0 == 0 {
                return (rises(raw, TX_END_BIT) || !rise).then_some(cursor);
            }
            let end0 = add(cursor, d0, live.period);
            if !rise {
                for (half, at, ticks) in [(2 * word, cursor, d0), (2 * word + 1, end0, d1)] {
                    if ticks != 0 && self.opens(live, level, half, at) {
                        return Some(at);
                    }
                    if self.half(half).1 != level.0 {
                        level = (!level.0, at);
                    }
                }
            }
            if d1 == 0 {
                let at_thr = since + 1 == live.tx_lim;
                if !rise || (at_thr && rises(raw, TX_THR_BIT)) || rises(raw, TX_END_BIT) {
                    return Some(end0);
                }
                return None;
            }
            let end1 = add(end0, d1, live.period);
            let at_thr = since + 1 == live.tx_lim;
            if at_thr && (!rise || rises(raw, TX_THR_BIT)) {
                return Some(end1);
            }
            if at_thr {
                raw |= TX_THR_BIT;
                since = 0;
            } else {
                since += 1;
            }
            begun += 1;
            word = (word + 1) % BLOCK_WORDS;
            cursor = end1;
        }
    }
}

fn reset_word(offset: u32) -> Option<u32> {
    Some(match offset {
        0x20 | 0x24 | 0x28 | 0x2c => CONF_RESET,
        0x30 | 0x38 | 0x40 | 0x48 => RX_CONF0_RESET,
        0x34 | 0x3c | 0x44 | 0x4c => RX_CONF1_RESET,
        INT_RAW | INT_ST | INT_ENA | INT_CLR => 0,
        0x90 | 0x94 | 0x98 | 0x9c => 0,
        0xa0 | 0xa4 | 0xa8 | 0xac => LIM_RESET,
        0xb0 | 0xb4 | 0xb8 | 0xbc => LIM_RESET,
        SYS_CONF => SYS_RESET,
        TX_SIM | REF_CNT_RST => 0,
        _ => return None,
    })
}

fn is_rx_conf1(offset: u32) -> bool {
    matches!(offset, 0x34 | 0x3c | 0x44 | 0x4c)
}

fn mem_index(offset: u32) -> Option<usize> {
    let index = offset.checked_sub(MEM)? / 4;
    (offset & 3 == 0 && (index as usize) < MEM_WORDS).then_some(index as usize)
}

fn halves(word: u32) -> (u32, bool, u32, bool) {
    (
        word & 0x7fff,
        word & 1 << 15 != 0,
        (word >> 16) & 0x7fff,
        word & 1 << 31 != 0,
    )
}

fn add(at: Tick, rmt_ticks: u32, period: u64) -> Tick {
    Tick(at.0 + u64::from(rmt_ticks) * period)
}

fn picoseconds(rmt_ticks: u32, period: u64) -> u64 {
    let soc = u128::from(rmt_ticks) * u128::from(period);
    u64::try_from(soc * 1_000_000_000_000 / u128::from(TICK_HZ)).expect("a pulse duration fits")
}

/// Whether every wired pad of `routes` takes a transmission whole.
fn whole(routes: &[Route]) -> bool {
    routes.iter().all(|route| route.whole || !route.netted)
}

fn done_from(live: Live, end: Tick) -> Done {
    Done {
        start: live.start,
        end,
        idle: live.idle,
        pads: live.pads,
        pulses: live.pulses,
    }
}

fn expand(done: Done) -> Vec<Train> {
    done.pads
        .into_iter()
        .map(|pad| Train {
            start: done.start,
            end: done.end,
            idle: done.idle,
            pad,
            pulses: done.pulses.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const APB: u64 = 6;

    fn pad() -> Route {
        Route {
            pad: 0,
            netted: true,
            inverted: false,
            whole: true,
        }
    }

    fn entry(d0: u32, level0: bool, d1: u32, level1: bool) -> u32 {
        d0 | u32::from(level0) << 15 | d1 << 16 | u32::from(level1) << 31
    }

    fn sys(div_num: u32) -> u32 {
        1 | 1 << 24 | SCLK_ACTIVE | div_num << 4
    }

    fn conf(div: u32, idle: bool) -> u32 {
        1 | 1 << 4 | 1 << 6 | div << 8 | 1 << 16 | u32::from(idle) << 5
    }

    fn put(rmt: &mut Rmt, offset: u32, value: u32) {
        assert_eq!(rmt.write(Tick(0), offset, value, APB, &[pad()]), Ok(false));
    }

    fn arm(div: u32, div_num: u32, lim: u32, idle: bool, words: &[u32]) -> Rmt {
        let mut rmt = Rmt::new();
        put(&mut rmt, SYS_CONF, sys(div_num));
        put(&mut rmt, CH0_TX_LIM, lim);
        put(&mut rmt, INT_ENA, TX_END_BIT | TX_THR_BIT);
        for (index, word) in words.iter().enumerate() {
            put(&mut rmt, MEM + 4 * index as u32, *word);
        }
        assert_eq!(
            rmt.write(Tick(0), CH0CONF0, conf(div, idle), APB, &[pad()]),
            Ok(true)
        );
        rmt
    }

    #[test]
    fn a_zero_first_half_ends_at_the_entry_start_with_no_train() {
        let mut rmt = arm(1, 0, 128, false, &[0]);
        assert!(rmt.drain().is_empty());
        assert_eq!(rmt.read(Tick(0), INT_RAW).unwrap() & TX_END_BIT, TX_END_BIT);
        assert!(!rmt.sending(Tick(0)));
    }

    /// A servo's frames end a train at each edge of a long level, and the run is told of each
    /// ahead. A frame of colours that ends in a long low is one train.
    #[test]
    fn a_long_level_ends_a_train_at_its_edges() {
        const PERIOD: u64 = 80 * APB; // 1 us
        let run = |words: &[u32]| {
            let mut rmt = arm(80, 0, 128, false, words);
            let mut trains = rmt.drain();
            while let Some(at) = rmt.upcoming() {
                rmt.settle(at);
                let ended = rmt.drain();
                assert!(ended.iter().all(|train| train.end == at), "{ended:?}");
                trains.extend(ended);
            }
            let times = trains.into_iter().map(|train| {
                let us = train
                    .pulses
                    .iter()
                    .map(|&(level, ps)| (level, ps / 1_000_000));
                let (start, end) = (train.start.0 / PERIOD, train.end.0 / PERIOD);
                (start, end, train.idle, us.collect::<Vec<_>>())
            });
            times.collect::<Vec<_>>()
        };
        let servo = [
            entry(1_500, true, 18_500, false),
            entry(300, true, 300, true),
            0,
        ];
        assert_eq!(
            run(&servo),
            [
                (0, 0, true, vec![]),
                (0, 1_500, false, vec![(true, 1_500)]),
                (1_500, 20_000, true, vec![(false, 18_500)]),
                (20_000, 20_600, false, vec![(true, 300), (true, 300)]),
            ]
        );
        let colours = [entry(1, true, 2, false), entry(2, true, 1_000, false), 0];
        let levels = vec![(true, 1), (false, 2), (true, 2), (false, 1_000)];
        assert_eq!(run(&colours), [(0, 1_005, false, levels)]);
    }

    /// A poll leaves the channel out until [`Rmt::moves`]. One settled only then ends the same
    /// trains at the same ticks, and raises the same bits, as one settled at each microsecond.
    #[test]
    fn a_channel_settled_only_when_it_moves_ends_each_train_on_time() {
        const PERIOD: u64 = 80 * APB; // 1 us
        let servo = entry(1_500, true, 18_500, false);
        let low_first = entry(1_000, false, 2_000, true);
        let halves = entry(300, true, 300, true);
        let colour = entry(1, true, 2, false);
        let trains: [&[u32]; 5] = [
            &[servo, halves, entry(700, false, 900, true), 0],
            &[low_first, entry(1_000, false, 0, false)],
            &[colour, low_first, colour, entry(2, true, 0, false)],
            &[colour, colour, entry(2, true, 1_000, false), 0],
            &[halves, halves, entry(500, false, 500, true), 0],
        ];
        for (words, idle) in trains
            .iter()
            .flat_map(|&words| [(words, false), (words, true)])
        {
            let mut each = arm(80, 0, 2, idle, words);
            let mut due = each.clone();
            for us in 0..25_000 {
                let now = Tick(us * PERIOD);
                each.settle(now);
                if due.moves().is_some_and(|at| at <= now) {
                    due.settle(now);
                }
                assert_eq!(
                    due.drain(),
                    each.drain(),
                    "{words:x?}, idle {idle}, {us} us"
                );
                assert_eq!(due.words, each.words, "{words:x?}, idle {idle}, {us} us");
            }
            assert!(each.quiet() && due.quiet());
        }
    }

    /// Forty-eight words with no end word run round until something stops them. Once nothing
    /// feeds the channel it sends the 48 it holds and ends, whatever the ticks it is settled at,
    /// and its next events are the ones it had. One that is fed again runs to its limit.
    #[test]
    fn a_channel_nothing_feeds_sends_its_words_once_more_and_ends() {
        let words: Vec<u32> = (0..48).map(|n| entry(4, true, 4 + n % 3, false)).collect();
        let entries = |ticks: &[u64], fed: Option<u64>| {
            let mut rmt = arm(1, 0, 24, false, &words);
            rmt.settle(Tick(90 * APB - 1)); // The eleventh entry began at 89.
            rmt.feed(Tick(90 * APB - 1), false);
            if let Some(at) = fed {
                rmt.feed(Tick(at * APB), true);
            }
            let due = rmt.upcoming();
            for &at in ticks {
                rmt.settle(Tick(at * APB));
            }
            let trains = rmt.drain();
            let sent: Vec<usize> = trains.iter().map(|train| train.pulses.len() / 2).collect();
            (sent, rmt.take_refused().is_some(), due)
        };
        let (sent, refused, due) = entries(&[100_000], None);
        assert_eq!((sent.as_slice(), refused), ([11 + 48].as_slice(), false));
        assert!(due.is_some());
        assert_eq!(entries(&[100, 300, 301, 100_000], None), (sent, false, due));
        let (sent, refused, _) = entries(&[1_000_000], Some(100));
        assert_eq!((sent.as_slice(), refused), ([].as_slice(), true));
    }

    #[test]
    fn tx_stop_reads_back_clear_and_that_word_does_not_stop_a_later_send() {
        let mut idle = Rmt::new();
        put(&mut idle, SYS_CONF, sys(0));
        assert_eq!(
            idle.write(Tick(0), CH0CONF0, TX_STOP, APB, &[pad()]),
            Ok(false)
        );
        let read = idle.read(Tick(0), CH0CONF0).unwrap();
        assert_eq!(read & TX_STOP, 0);
        let mut sending = arm(1, 0, 128, false, &[entry(8, true, 8, false), 0]);
        assert_eq!(
            sending.write(Tick(0), CH0CONF0, read, APB, &[pad()]),
            Ok(false)
        );
        assert!(sending.sending(Tick(0)));
    }

    #[test]
    fn a_start_keeps_the_refused_conf_word() {
        let mut rmt = Rmt::new();
        let err = rmt
            .write(Tick(0), CH0CONF0, conf(2, false), APB, &[pad()])
            .unwrap_err();
        assert_eq!(err, "fifo");
        assert_eq!(rmt.read(Tick(0), CH0CONF0), Some(CONF_RESET));
    }

    #[test]
    fn each_refused_setting_names_itself_and_writes_nothing() {
        let reasons = [
            (0x24, TX_START, "channel"),
            (0x24, IDLE_OUT_EN, "channel"),
            (0x2c, DMA_ACCESS, "dma"),
            (0x2c, DMA_ACCESS | TX_START, "channel"),
            (TX_SIM, TX_SIM_EN, "sync"),
            (0x34, RX_EN, "rx"),
        ];
        for (offset, value, reason) in reasons {
            let mut rmt = Rmt::new();
            assert_eq!(
                rmt.write(Tick(0), offset, value, APB, &[pad()]),
                Err(reason),
                "offset {offset:#x}"
            );
        }
        let mut ready = Rmt::new();
        put(&mut ready, SYS_CONF, sys(0));
        let start = [
            (sys(0) | MEM_FORCE_PD, conf(2, false), "power_down"),
            (1, conf(2, false), "clock_source"),
            (1 | 1 << 24, conf(2, false), "sclk_active"),
            (sys(0) | 1 << 12, conf(2, false), "fractional_divider"),
            (
                sys(0),
                (conf(2, false) & !(0xf << 16)) | (2 << 16),
                "mem_size",
            ),
            (
                sys(0),
                CONF_RESET | TX_START | MEM_TX_WRAP | IDLE_OUT_EN,
                "carrier",
            ),
            (sys(0), conf(2, false) | TX_CONTI, "loop"),
            (sys(0), conf(2, false) & !MEM_TX_WRAP, "no_wrap"),
            (sys(0), conf(2, false) & !IDLE_OUT_EN, "idle_out"),
        ];
        for (sys_word, conf_word, reason) in start {
            let mut rmt = Rmt::new();
            put(&mut rmt, SYS_CONF, sys_word);
            assert_eq!(
                rmt.write(Tick(0), CH0CONF0, conf_word, APB, &[pad()]),
                Err(reason)
            );
            assert_eq!(rmt.read(Tick(0), CH0CONF0), Some(CONF_RESET));
        }
        let mut inverted = Rmt::new();
        put(&mut inverted, SYS_CONF, sys(0));
        let flipped = Route {
            inverted: true,
            ..pad()
        };
        assert_eq!(
            inverted.write(Tick(0), CH0CONF0, conf(2, false), APB, &[flipped]),
            Err("inverted")
        );
        let mut sending = arm(1, 0, 128, false, &[entry(8, true, 8, false), 0]);
        assert_eq!(
            sending.write(Tick(0), CH0CONF0, TX_STOP | 1 << 21, APB, &[pad()]),
            Err("stop_while_sending")
        );
        assert_eq!(
            sending.write(Tick(0), CH0CONF0, TX_START, APB, &[pad()]),
            Err("start_while_sending")
        );
        assert_eq!(
            ready.write(Tick(0), CH0CONF0, conf(2, false), APB, &[pad()]),
            Ok(true)
        );
    }
}
