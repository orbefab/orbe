//! The RMT: 8 channels that each send or receive a run of levels, held in a memory they share.
//!
//! The memory is 512 words, and channel n's part starts at word 64n and takes `MEM_SIZE` blocks
//! of 64, past the end back at word 0. A word holds two entries, the low one first, each with a
//! level and how many channel clocks it lasts. A length of 0 ends the run. The channel clock is
//! the APB clock or `REF_TICK` over `DIV_CNT`.
//!
//! A send reads each word as it reaches it, so the sketch may refill the memory behind it. With
//! `MEM_TX_WRAP_EN` it goes on from the start of its part, and `TX_THR_EVENT` rises each time
//! another `TX_LIM` words have gone out. With `TX_CONTI_MODE` it starts over after the end mark,
//! one channel clock later. A send that runs off its memory raises `ERR` and stops.
//!
//! A receive starts at the first edge, and stores the time from each edge to the next. After
//! `IDLE_THRES` clocks with no edge it stores an end mark and raises `RX_END`. Past the end of
//! its memory it stores nothing more and raises `ERR`, which stays until the write pointer is
//! reset. The filter drops a pulse shorter than `RX_FILTER_THRES` APB clocks.
//!
//! A store that clears `RX_EN` ends a receiver that waits for its first edge. A run already under
//! way goes on to its end and raises `RX_END`, since IDF's `rmt_isr_handle_rx_done` says of this
//! chip that the receiver cannot be disabled once it is enabled, and ignores that run. A change of
//! the clock, or the clock off, drops such a run.
//!
//! The manual leaves these open, and the model takes the plain reading: a send starts at the
//! store that asks for it, a start while the channel sends does nothing, `TX_THR_EVENT` rises as
//! the last of its words ends, a receiver sees its input at each channel clock, and a time over
//! 32,767 clocks keeps its low 15 bits. The model does not check `MEM_OWNER`, and the state bits
//! of `RMT_CHnSTATUS_REG` read 0.
//!
//! The model refuses the carrier, the FIFO registers, a use of the memory while it is off or
//! read as a FIFO, and a change of the clock while a channel sends or receives.
//!
//! ESP32 TRM v5.9, chapter 30, and IDF v5.5.5, `components/soc/esp32/register/soc/rmt_reg.h`,
//! `components/hal/esp32/include/hal/rmt_ll.h` and `components/esp_driver_rmt/src/rmt_rx.c`.

use super::blocks::Refused;
use super::outputs::NEVER;
use super::uart::Clocks;
use crate::s3::Tick;

pub(crate) const BASE: u32 = 0x3ff5_6000;
pub(crate) const CHANNELS: usize = 8;
const PART: &str = "the RMT";
const CLOCK_CHANGE: Refused = Refused::Setting(
    PART,
    "a change of the clock while a channel sends or receives",
);

const CONF: u32 = 0x20;
const STATUS: u32 = 0x60;
const ADDR: u32 = 0x80;
const INT_RAW: u32 = 0xa0;
const INT_ST: u32 = 0xa4;
const INT_ENA: u32 = 0xa8;
const INT_CLR: u32 = 0xac;
const CARRIER: u32 = 0xb0;
const TX_LIM: u32 = 0xd0;
const APB_CONF: u32 = 0xf0;
const DATE: u32 = 0xfc;
const DATE_VALUE: u32 = 0x1602_2600;
const MEMORY: std::ops::Range<u32> = 0x800..0x1000;
const WORDS: usize = 512;
const BLOCK: usize = 64;

const CONF0_RESET: u32 = 0x3110_0002;
const DIV_CNT: u32 = 0xff;
const IDLE_THRES_SHIFT: u32 = 8;
const MEM_SIZE_SHIFT: u32 = 24;
const CARRIER_EN: u32 = 1 << 28;
/// `RMT_MEM_PD`, in channel 0's `CONF0`.
const MEM_PD: u32 = 1 << 30;

const CONF1_RESET: u32 = 0xf20;
const TX_START: u32 = 1 << 0;
const RX_EN: u32 = 1 << 1;
const MEM_WR_RST: u32 = 1 << 2;
const MEM_RD_RST: u32 = 1 << 3;
const APB_MEM_RST: u32 = 1 << 4;
const TX_CONTI_MODE: u32 = 1 << 6;
const RX_FILTER_EN: u32 = 1 << 7;
const RX_FILTER_THRES_SHIFT: u32 = 8;
const REF_CNT_RST: u32 = 1 << 16;
/// `RMT_REF_ALWAYS_ON_CHn`: the APB clock, or `REF_TICK` when clear.
const APB_CLOCK: u32 = 1 << 17;
const IDLE_OUT_LV: u32 = 1 << 18;
const IDLE_OUT_EN: u32 = 1 << 19;
/// The bits a store sets off, which read 0.
const STROBES: u32 = TX_START | MEM_WR_RST | MEM_RD_RST | APB_MEM_RST | REF_CNT_RST;

const FIFO_MASK: u32 = 1 << 0;
const MEM_TX_WRAP_EN: u32 = 1 << 1;

/// Channel 0's interrupt bits. Channel n's lie 3n further, and its threshold's n further.
const TX_END: u32 = 1 << 0;
const RX_END: u32 = 1 << 1;
const ERR: u32 = 1 << 2;
const TX_THR_EVENT: u32 = 1 << 24;

/// The length of an entry, whose level is the bit above it.
const LENGTH: u32 = 0x7fff;

/// A send under way.
#[derive(Clone, Copy, Debug)]
struct Sending {
    /// The word it is on, and whether that is on its high entry.
    word: u32,
    high: bool,
    /// The end of the entry, or of the clock between two runs of a send that repeats.
    until: Tick,
    between: bool,
    /// The words it has sent since the last threshold.
    sent: u32,
}

/// A receiver that is on.
#[derive(Clone, Copy, Debug)]
struct Receiving {
    /// The tick the channel clock counts from.
    origin: Tick,
    /// The level of the input, and the one the receiver has seen.
    input: bool,
    level: bool,
    /// The channel clock at which it sees an input that differs.
    sees: u64,
    /// The channel clock of the last edge of a run.
    last: Option<u64>,
    /// `RX_EN` was cleared inside this run, which is its last.
    ends: bool,
}

#[derive(Clone, Debug)]
struct Channel {
    conf0: u32,
    conf1: u32,
    carrier: u32,
    limit: u32,
    send: Option<Sending>,
    /// The word the next send, or the one under way, reads next.
    reads: usize,
    level: bool,
    receive: Option<Receiving>,
    /// The entry the receiver writes next, and whether it ran out of memory.
    writes: usize,
    full: bool,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            conf0: CONF0_RESET,
            conf1: CONF1_RESET,
            carrier: 0x0040_0040,
            limit: 0x80,
            send: None,
            reads: 0,
            level: false,
            receive: None,
            writes: 0,
            full: false,
        }
    }

    /// The words of its memory.
    fn size(&self) -> usize {
        (self.conf0 >> MEM_SIZE_SHIFT & 0xf) as usize * BLOCK
    }

    /// The ticks of its source clock and of its channel clock.
    fn clock(&self, clocks: Clocks) -> u64 {
        let source = if self.conf1 & APB_CLOCK != 0 {
            clocks.apb
        } else {
            clocks.ref_tick
        };
        match self.conf0 & DIV_CNT {
            0 => 256 * source,
            divider => u64::from(divider) * source,
        }
    }

    /// The level between two runs. Without `IDLE_OUT_EN` it is the end mark's.
    fn idle(&self, mark: bool) -> bool {
        if self.conf1 & IDLE_OUT_EN != 0 {
            self.conf1 & IDLE_OUT_LV != 0
        } else {
            mark
        }
    }

    /// The next step of its receiver and its tick: an edge to see (`true`), or the end of a run.
    fn receives(&self, clocks: Clocks) -> Option<(Tick, bool)> {
        let receive = self.receive.as_ref()?;
        let edge = (receive.input != receive.level).then_some(receive.sees);
        let idle = u64::from(self.conf0 >> IDLE_THRES_SHIFT & 0xffff);
        let end = receive.last.map(|last| last + idle.max(1));
        let (at, edge) = match (edge, end) {
            (Some(edge), Some(end)) if end < edge => (end, false),
            (Some(edge), _) => (edge, true),
            (None, end) => (end?, false),
        };
        Some((Tick(receive.origin.0 + at * self.clock(clocks)), edge))
    }

    /// Follows a change of its clock when `clocked`.
    fn restart_clock(&mut self, now: Tick, clocked: bool) -> Result<(), Refused> {
        if clocked && self.busy() {
            return Err(CLOCK_CHANGE);
        }
        if clocked {
            self.receive = self.receive.filter(|receive| !receive.ends);
        }
        if clocked && let Some(receive) = &mut self.receive {
            receive.origin = now;
        }
        Ok(())
    }

    /// Whether it sends, or is inside a run it receives with `RX_EN` still set.
    fn busy(&self) -> bool {
        let receives = |receive: Receiving| {
            !receive.ends && (receive.last.is_some() || receive.input != receive.level)
        };
        self.send.is_some() || self.receive.is_some_and(receives)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Rmt {
    clocks: Clocks,
    channels: [Channel; CHANNELS],
    memory: Box<[u32; WORDS]>,
    raw: u32,
    int_ena: u32,
    apb_conf: u32,
    /// The channels whose receiver is on.
    listening: u8,
}

impl Rmt {
    pub(crate) fn new(clocks: Clocks) -> Rmt {
        Rmt {
            clocks,
            channels: std::array::from_fn(|_| Channel::new()),
            memory: Box::new([0; WORDS]),
            raw: 0,
            int_ena: 0,
            apb_conf: 0,
            listening: 0,
        }
    }

    /// Whether a channel sends, or is inside a run it receives.
    pub(crate) fn busy(&self) -> bool {
        self.channels.iter().any(Channel::busy)
    }

    /// Follows a change of the clocks, once settled at `now`.
    pub(crate) fn reclock(&mut self, now: Tick, clocks: Clocks) -> Result<(), Refused> {
        if clocks == self.clocks {
            return Ok(());
        }
        if self.busy() {
            return Err(CLOCK_CHANGE);
        }
        self.clocks = clocks;
        for receive in self.channels.iter_mut().filter_map(|c| c.receive.as_mut()) {
            receive.origin = now;
        }
        Ok(())
    }

    pub(crate) fn level(&self, channel: usize) -> bool {
        self.channels[channel].level
    }

    /// Whether `channel` is in a send that ends by itself.
    pub(crate) fn sends(&self, channel: usize) -> bool {
        let channel = &self.channels[channel];
        channel.send.is_some() && channel.conf1 & TX_CONTI_MODE == 0
    }

    /// Whether `channel` sends over and over.
    pub(crate) fn repeats(&self, channel: usize) -> bool {
        let channel = &self.channels[channel];
        channel.send.is_some() && channel.conf1 & TX_CONTI_MODE != 0
    }

    /// A tick the send of channel `index` does not end before, by what its memory holds now.
    pub(crate) fn sends_until(&self, index: usize) -> Tick {
        let channel = &self.channels[index];
        let Some(send) = channel.send else {
            return NEVER;
        };
        let size = channel.size();
        let wraps = self.apb_conf & MEM_TX_WRAP_EN != 0;
        let words = channel.reads..if wraps { channel.reads + size } else { size };
        let words = words.map(|at| self.memory[(index * BLOCK + at % size.max(1)) % WORDS]);
        let entries = words.flat_map(|word| [word, word >> 16]);
        let high = (!send.high).then_some(send.word >> 16);
        let lengths = high.into_iter().chain(entries).map(|entry| entry & LENGTH);
        let clocks: u32 = lengths.take_while(|&length| length != 0).sum();
        Tick(send.until.0 + u64::from(clocks) * channel.clock(self.clocks))
    }

    pub(crate) fn interrupt(&self) -> bool {
        self.raw & self.int_ena != 0
    }

    /// Notes which channels' receivers are on.
    fn listen(&mut self) {
        let on = |(index, channel): (usize, &Channel)| u8::from(channel.receive.is_some()) << index;
        self.listening = self.channels.iter().enumerate().map(on).sum();
    }

    /// Drops the runs that go on with `RX_EN` clear, as the block's clock turns off.
    pub(crate) fn rest(&mut self) {
        for channel in &mut self.channels {
            channel.receive = channel.receive.filter(|receive| !receive.ends);
        }
        self.listen();
    }

    /// The channels whose receiver is on, one bit each.
    pub(crate) fn listening(&self) -> u8 {
        self.listening
    }

    /// The next tick at which a channel steps.
    pub(crate) fn next(&self) -> Option<Tick> {
        let steps = self.channels.iter().map(|channel| {
            let sends = channel.send.map(|send| send.until);
            let receives = channel.receives(self.clocks).map(|(at, _)| at);
            sends.into_iter().chain(receives).min()
        });
        steps.flatten().min()
    }

    /// Runs every step through `now`.
    pub(crate) fn settle(&mut self, now: Tick) {
        for index in 0..CHANNELS {
            while let Some(send) = self.channels[index].send.filter(|send| send.until <= now) {
                self.send_on(index, send);
            }
            while let Some((at, edge)) = self.channels[index].receives(self.clocks)
                && at <= now
            {
                self.receive_on(index, edge);
            }
        }
    }

    fn raise(&mut self, index: usize, bit: u32) {
        self.raw |= if bit == TX_THR_EVENT {
            bit << index
        } else {
            bit << (3 * index)
        };
    }

    /// Goes on from the end of an entry.
    fn send_on(&mut self, index: usize, mut send: Sending) {
        if send.between {
            if self.channels[index].conf1 & TX_CONTI_MODE == 0 {
                self.channels[index].send = None;
                return;
            }
            return self.send_word(index, send.until, send.sent);
        }
        if !send.high {
            send.high = true;
            return self.send_entry(index, send);
        }
        let limit = self.channels[index].limit;
        send.sent += 1;
        if send.sent == limit {
            send.sent = 0;
            self.raise(index, TX_THR_EVENT);
        }
        self.send_word(index, send.until, send.sent);
    }

    /// Reads the next word at `at` and starts on it.
    fn send_word(&mut self, index: usize, at: Tick, sent: u32) {
        let channel = &mut self.channels[index];
        if channel.reads >= channel.size() {
            if self.apb_conf & MEM_TX_WRAP_EN == 0 || channel.size() == 0 {
                channel.send = None;
                channel.level = channel.idle(false);
                return self.raise(index, ERR);
            }
            channel.reads = 0;
        }
        let word = self.memory[(index * BLOCK + channel.reads) % WORDS];
        channel.reads += 1;
        let (high, between) = (false, false);
        let until = at;
        self.send_entry(
            index,
            Sending {
                word,
                high,
                until,
                between,
                sent,
            },
        );
    }

    /// Starts the entry of `send`'s word, at the end of the last one.
    fn send_entry(&mut self, index: usize, mut send: Sending) {
        let entry = send.word >> if send.high { 16 } else { 0 };
        let level = entry >> 15 & 1 != 0;
        let clock = self.channels[index].clock(self.clocks);
        let channel = &mut self.channels[index];
        if entry & LENGTH != 0 {
            channel.level = level;
            send.until = Tick(send.until.0 + u64::from(entry & LENGTH) * clock);
            channel.send = Some(send);
            return;
        }
        channel.level = channel.idle(level);
        channel.send = None;
        if channel.conf1 & TX_CONTI_MODE != 0 {
            channel.reads = 0;
            let until = Tick(send.until.0 + clock);
            let between = true;
            channel.send = Some(Sending {
                until,
                between,
                ..send
            });
        }
        self.raise(index, TX_END);
    }

    /// Takes the level of channel `index`'s input at `at`.
    pub(crate) fn note(&mut self, index: usize, at: Tick, level: bool) {
        let clocks = self.clocks;
        let channel = &mut self.channels[index];
        let clock = channel.clock(clocks);
        let filter = if channel.conf1 & RX_FILTER_EN != 0 {
            u64::from(channel.conf1 >> RX_FILTER_THRES_SHIFT & 0xff) * clocks.apb
        } else {
            0
        };
        let Some(receive) = &mut channel.receive else {
            return;
        };
        if level != receive.input {
            receive.input = level;
            receive.sees = (at.0 + filter - receive.origin.0).div_ceil(clock);
        }
    }

    /// Sees an edge, or the end of a run.
    fn receive_on(&mut self, index: usize, edge: bool) {
        let channel = &mut self.channels[index];
        let receive = channel.receive.as_mut().expect("a receiver that is on");
        let level = u32::from(receive.level) << 15;
        if edge {
            let since = receive.last.replace(receive.sees);
            receive.level = receive.input;
            if let Some(since) = since {
                let length = (receive.sees - since) as u32 & LENGTH;
                self.store_entry(index, level | length);
            }
            return;
        }
        receive.last = None;
        if receive.ends {
            channel.receive = None;
            self.listen();
        }
        self.store_entry(index, level);
        // The next run starts on a word of its own.
        let channel = &mut self.channels[index];
        channel.writes = channel.writes.next_multiple_of(2);
        self.raise(index, RX_END);
    }

    fn store_entry(&mut self, index: usize, entry: u32) {
        let channel = &mut self.channels[index];
        if channel.writes >= 2 * channel.size() {
            channel.full = true;
            return self.raise(index, ERR);
        }
        let word = &mut self.memory[(index * BLOCK + channel.writes / 2) % WORDS];
        *word = match channel.writes % 2 {
            0 => entry,
            _ => *word & 0xffff | entry << 16,
        };
        channel.writes += 1;
    }

    fn reaches_memory(&self) -> Result<(), Refused> {
        let refused = |what| Err(Refused::Setting(PART, what));
        if self.channels[0].conf0 & MEM_PD != 0 {
            return refused("a use of its memory with the memory off");
        }
        if self.apb_conf & FIFO_MASK == 0 {
            return refused("a use of its memory as a FIFO");
        }
        Ok(())
    }

    /// The register or the word of memory at `offset`, once settled.
    pub(crate) fn read(&self, offset: u32) -> Option<Result<u32, Refused>> {
        if MEMORY.contains(&offset) {
            let word = self.memory[(offset - MEMORY.start) as usize / 4];
            return Some(self.reaches_memory().map(|()| word));
        }
        let index = |first: u32| (offset - first) as usize / 4;
        Some(Ok(match offset {
            CONF..STATUS => {
                let channel = &self.channels[index(CONF) / 2];
                match offset & 4 {
                    0 => channel.conf0,
                    _ => channel.conf1,
                }
            }
            STATUS..ADDR => {
                let index = index(STATUS);
                let channel = &self.channels[index];
                let at = |word: usize| (index * BLOCK + word) as u32 & 0x3ff;
                let full = u32::from(channel.full) << 28;
                at(channel.writes.div_ceil(2)) | at(channel.reads) << 12 | full
            }
            INT_RAW => self.raw,
            INT_ST => self.raw & self.int_ena,
            INT_ENA => self.int_ena,
            INT_CLR => 0,
            CARRIER..TX_LIM => self.channels[index(CARRIER)].carrier,
            TX_LIM..APB_CONF => self.channels[index(TX_LIM)].limit,
            APB_CONF => self.apb_conf,
            DATE => DATE_VALUE,
            _ => return None,
        }))
    }

    /// A store at `now`, once settled there. `input` gives the level of a channel's input.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        input: impl Fn(u8) -> bool,
    ) -> Option<Result<(), Refused>> {
        if MEMORY.contains(&offset) {
            self.memory[(offset - MEMORY.start) as usize / 4] = value;
            return Some(self.reaches_memory());
        }
        let index = |first: u32| (offset - first) as usize / 4;
        match offset {
            CONF..STATUS if offset & 4 == 0 => {
                let channel = &mut self.channels[index(CONF) / 2];
                let clocked = (channel.conf0 ^ value) & DIV_CNT != 0;
                channel.conf0 = value;
                let followed = channel.restart_clock(now, clocked);
                self.listen();
                return Some(followed);
            }
            CONF..STATUS => {
                let index = index(CONF) / 2;
                return Some(self.control(now, index, value, input(index as u8)));
            }
            INT_ENA => self.int_ena = value,
            INT_CLR => {
                let full = self.channels.iter().enumerate().filter(|(_, c)| c.full);
                let stands = full.fold(0, |bits, (index, _)| bits | ERR << (3 * index));
                self.raw &= !value | stands;
            }
            CARRIER..TX_LIM => self.channels[index(CARRIER)].carrier = value,
            TX_LIM..APB_CONF => self.channels[index(TX_LIM)].limit = value & 0x1ff,
            APB_CONF => self.apb_conf = value & (FIFO_MASK | MEM_TX_WRAP_EN),
            _ => return None,
        }
        Some(Ok(()))
    }

    /// A store to `CONF1` of channel `index`, whose input is at `input`.
    fn control(&mut self, now: Tick, index: usize, value: u32, input: bool) -> Result<(), Refused> {
        let channel = &mut self.channels[index];
        let clocked = (channel.conf1 ^ value) & APB_CLOCK != 0 || value & REF_CNT_RST != 0;
        channel.conf1 = value & !STROBES;
        channel.restart_clock(now, clocked)?;
        if value & MEM_RD_RST != 0 {
            channel.reads = 0;
        }
        if value & MEM_WR_RST != 0 {
            (channel.writes, channel.full) = (0, false);
        }
        if channel.send.is_none() {
            channel.level = channel.idle(false);
        }
        if value & RX_EN != 0 && channel.receive.is_none() {
            channel.receive = Some(Receiving {
                origin: now,
                input,
                level: input,
                sees: 0,
                last: None,
                ends: false,
            });
        }
        if let Some(receive) = &mut channel.receive {
            receive.ends = value & RX_EN == 0;
            if receive.ends && receive.last.is_none() {
                channel.receive = None;
            }
        }
        self.listen();
        let channel = &self.channels[index];
        if value & TX_START != 0 && channel.send.is_none() {
            if channel.conf0 & CARRIER_EN != 0 {
                return Err(Refused::Setting(PART, "a carrier on what a channel sends"));
            }
            self.reaches_memory()?;
            self.send_word(index, now, 0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APB: u64 = 6;

    fn rmt() -> Rmt {
        let mut rmt = Rmt::new(Clocks {
            apb: APB,
            ref_tick: 480,
        });
        store(&mut rmt, 0, APB_CONF, FIFO_MASK);
        rmt
    }

    fn store(rmt: &mut Rmt, now: u64, offset: u32, value: u32) {
        rmt.settle(Tick(now));
        let stored = rmt.write(Tick(now), offset, value, |_| false);
        stored.unwrap().unwrap();
    }

    fn load(rmt: &Rmt, offset: u32) -> u32 {
        rmt.read(offset).unwrap().unwrap()
    }

    /// Sets up channel `n` with one block and `divider`.
    fn channel(rmt: &mut Rmt, n: u32, divider: u32, idle: u32) {
        let conf0 = divider | idle << IDLE_THRES_SHIFT | 1 << MEM_SIZE_SHIFT;
        store(rmt, 0, CONF + 8 * n, conf0);
    }

    /// The edges channel `n` sends through `end`.
    fn edges(rmt: &mut Rmt, n: usize, end: u64) -> Vec<(u64, bool)> {
        let mut edges = Vec::new();
        let mut level = rmt.level(n);
        while let Some(at) = rmt.next().filter(|at| at.0 <= end) {
            rmt.settle(at);
            if rmt.level(n) != level {
                level = !level;
                edges.push((at.0, level));
            }
        }
        edges
    }

    #[test]
    fn a_loop_idles_one_clock_and_ends_after_its_round() {
        let mut rmt = rmt();
        channel(&mut rmt, 7, 1, 0);
        // One clock high and one low at 80 MHz, then two high and the end.
        store(&mut rmt, 0, 0x800 + 4 * 64 * 7, 0x0001_8001);
        store(&mut rmt, 0, 0x804 + 4 * 64 * 7, 0x0000_8002);
        let conf = APB_CLOCK | IDLE_OUT_EN | TX_CONTI_MODE;
        store(&mut rmt, 60, CONF + 8 * 7 + 4, conf | TX_START);
        assert!(rmt.level(7), "it starts at the store");
        let round = [(66, false), (72, true), (84, false), (90, true)];
        assert_eq!(edges(&mut rmt, 7, 90), round);
        assert_eq!(load(&rmt, INT_RAW), TX_END << 21);
        store(&mut rmt, 90, CONF + 8 * 7 + 4, conf & !TX_CONTI_MODE);
        assert_eq!(
            edges(&mut rmt, 7, 1_000),
            [(96, false), (102, true), (114, false)]
        );
        assert!(!rmt.busy());
    }

    #[test]
    fn a_send_past_its_memory_wraps_or_fails() {
        for wrap in [false, true] {
            let mut rmt = rmt();
            channel(&mut rmt, 0, 0, 0);
            store(&mut rmt, 0, APB_CONF, FIFO_MASK | u32::from(wrap) << 1);
            store(&mut rmt, 0, TX_LIM, 48);
            for word in 0..64 {
                store(&mut rmt, 0, 0x800 + 4 * word, 0x0001_8001);
            }
            store(&mut rmt, 0, CONF + 4, MEM_RD_RST | TX_START);
            // `REF_TICK` over 256, and two clocks a word.
            let word = 2 * 256 * 480;
            rmt.settle(Tick(48 * word - 1));
            assert_eq!(load(&rmt, INT_RAW), 0);
            rmt.settle(Tick(48 * word));
            assert_eq!(load(&rmt, INT_RAW), TX_THR_EVENT);
            rmt.settle(Tick(64 * word));
            assert_eq!(rmt.busy(), wrap);
            assert_eq!(load(&rmt, INT_RAW) & ERR != 0, !wrap);
        }
    }

    #[test]
    fn a_receiver_stores_what_fits_and_says_when_it_did_not() {
        let mut rmt = rmt();
        channel(&mut rmt, 2, 80, 100);
        let conf = CONF + 8 * 2 + 4;
        store(&mut rmt, 0, conf, APB_CLOCK | MEM_WR_RST);
        store(&mut rmt, 0, conf, APB_CLOCK | RX_EN);
        const US: u64 = 480;
        let hear = |rmt: &mut Rmt, from: u64, pulses: u64| {
            for edge in 0..2 * pulses {
                let at = Tick((from + 10 * edge) * US);
                rmt.settle(at);
                rmt.note(2, at, edge % 2 == 0);
            }
            rmt.settle(Tick((from + 20 * pulses + 100) * US));
        };
        hear(&mut rmt, 7, 2);
        assert_eq!(load(&rmt, INT_RAW), RX_END << 6);
        assert_eq!(load(&rmt, STATUS + 8) & 0x3ff, 2 * 64 + 2);
        let words = [0, 4].map(|at| load(&rmt, 0x800 + 4 * 64 * 2 + at));
        assert_eq!(words, [0x000a_800a, 0x0000_800a]);

        store(&mut rmt, 200 * US, INT_CLR, !0);
        hear(&mut rmt, 300, 70);
        let raw = load(&rmt, INT_RAW);
        assert_eq!(raw, (RX_END | ERR) << 6);
        store(&mut rmt, 2_000 * US, INT_CLR, !0);
        assert_eq!(load(&rmt, INT_RAW), ERR << 6, "it stands while full");
        store(&mut rmt, 2_000 * US, conf, APB_CLOCK | MEM_WR_RST);
        store(&mut rmt, 2_000 * US, INT_CLR, !0);
        assert_eq!(load(&rmt, INT_RAW), 0);
    }

    #[test]
    fn a_receiver_turned_off_ends_at_once_or_with_its_run() {
        let conf = CONF + 4;
        let on = || {
            let mut rmt = rmt();
            channel(&mut rmt, 0, 80, 100);
            store(&mut rmt, 0, conf, APB_CLOCK | RX_EN);
            rmt
        };
        const US: u64 = 480;
        let mut waits = on();
        store(&mut waits, 5 * US, conf, APB_CLOCK);
        waits.note(0, Tick(6 * US), true);
        assert_eq!((waits.listening(), waits.next()), (0, None));

        let mut run = on();
        run.note(0, Tick(10 * US), true);
        run.settle(Tick(15 * US));
        assert!(run.busy());
        store(&mut run, 15 * US, conf, APB_CLOCK);
        assert!(!run.busy(), "nobody waits for it");
        let mut other = run.clone();
        run.note(0, Tick(20 * US), false);
        run.settle(Tick(120 * US));
        assert_eq!((load(&run, INT_RAW), run.listening()), (RX_END, 0));
        assert_eq!(load(&run, 0x800), 0x0000_800a);

        store(&mut other, 20 * US, CONF, 8 | 1 << MEM_SIZE_SHIFT);
        assert_eq!((other.listening(), other.next()), (0, None));
    }

    #[test]
    fn what_the_rmt_does_not_do_is_refused_by_name() {
        let mut rmt = Rmt::new(Clocks {
            apb: APB,
            ref_tick: 480,
        });
        let mut write = |offset, value| rmt.write(Tick(0), offset, value, |_| false);
        assert!(
            write(0x800, 0)
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("FIFO")
        );
        assert!(write(APB_CONF, FIFO_MASK).unwrap().is_ok());
        let carrier = write(CONF + 4, TX_START).unwrap().unwrap_err();
        assert!(carrier.to_string().contains("a carrier"));
        assert!(write(CONF, MEM_PD).unwrap().is_ok());
        assert!(
            write(0x800, 0)
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("off")
        );
        assert!(write(0x00, 0).is_none(), "channel 0's FIFO");
        assert!(write(ADDR, 0).is_none());
    }
}
