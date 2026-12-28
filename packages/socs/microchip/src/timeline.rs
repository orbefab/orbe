//! The core on a host's timeline. Time is the oscillator's cycle count from power-on, which no
//! `CLKPR` write changes, so a host converts it to its own time with one fixed rate.
//!
//! The core runs whole instructions, so it can sit a few cycles past where the host asked it to
//! stop. Every effect keeps its own cycle anyway: a pin's drive changes in [`Timeline::drives`]
//! only once the host has reached that cycle, and a pad the host drives changes at the cycle the
//! host reached.
//!
//! An SPI master byte shifted with its pins held ([`Cpu::hold_spi`]) joins a burst on its `CS`
//! pin, or, on a bus with a target whose `CS` is tied, a burst no pin selects when no `CS` pin
//! was low. The burst ends at the first halt where any drive changes, so a target takes it
//! before that change lands, as it takes the last bit before `CS` rises or `DC` changes. A
//! burst no drive change ends, as on a bus whose target has its `CS` tied and whose firmware
//! drives no pin after its last byte, ends once the bus has sat idle for [`SPI_IDLE_MS`] after
//! its last byte, so a target takes every byte the firmware sent, at most that late. A byte whose
//! target answers is a burst of its own, which ends at its `SPIF`, where the host hands the core
//! the answer. On a bus of
//! shift registers the last bit each held byte leaves on `MOSI` waits for the next stop, and a
//! change of `MOSI` alone ends no burst, since no target reads it without a clock. So it lands
//! with the latch pin's rise at the end of the burst, with no stop of its own.
//!
//! The held SPI lines' shares ([`Cpu::hold_shift_spi`]) change at their own cycles, which
//! the timeline keeps without stopping there, so the host draws each byte's share where it
//! falls without a stop at every byte. It keeps them until the host says it needs none before
//! a cycle.
//!
//! A bit-banged bus ([`Timeline::hold_bang`]) gathers its bits as [`crate::bang`] says, and
//! its bursts end at the same halts as a held byte's, with their own idle end.

use std::collections::VecDeque;

use crate::bang::{Bangs, Collected, MidBit};
use crate::periph::spi::HeldByte;
use crate::{Channel, Cpu, I2cStamp, Level, PIN_COUNT, PinDrive, PinOrigin, Refused, Sent};

/// Milliseconds a burst waits with no held byte on the bus before it ends with no drive change.
/// A target takes the bytes no later than this after the last one, and a burst that pauses this
/// long goes as two records, the first with `CS` still held, which a target reads as one.
pub const SPI_IDLE_MS: u64 = 1;

/// Where [`Timeline::run_until`] stopped: at oscillator cycle `at` a drive changed, the chip
/// went into or out of a held reset, the ADC samples, a USART frame's stop bit ended, an SPI
/// burst sat idle for [`SPI_IDLE_MS`], or the chip refused what the firmware reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Halt {
    pub at: u64,
    /// The ADC's sample-and-hold is at `at`, waiting for [`Timeline::sample`].
    pub sample: bool,
    /// The chip stops at `at` on [`Cpu::refusal`], and the timeline runs no further.
    pub refused: bool,
    /// An SPI burst ends at `at`, waiting for [`Timeline::take_burst`].
    pub record: bool,
}

/// The SPI master bytes shifted with the pins held while one `CS` pin stayed low, or while
/// none was on a bus with a tied target, up to a drive change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpiBurst {
    /// The id of the pin whose low selected the targets, or `None` for a burst no pin selected,
    /// which reaches the targets whose `CS` is tied low.
    pub cs: Option<u32>,
    /// Each byte in the order a target reads its bits, most significant first.
    pub data: Vec<u8>,
    /// The oscillator cycle the first byte's shift began on.
    pub start: u64,
    /// The oscillator cycle of the halt it ends at, and while it is open its last byte's `SPIF`.
    pub end: u64,
    /// The oscillator cycles the fastest byte took, from its `SPDR` write to its `SPIF`.
    pub byte_cycles: u64,
    /// `CS` is no longer low from `end`. A burst no pin selected is never released.
    pub released: bool,
    /// It is one byte whose target answers on `MISO`.
    pub reads: bool,
    /// A bit-banged burst whose bits are no whole number of bytes: the count of the bits before
    /// the first whole byte, from 1 to 7, and those bits, the first most significant.
    pub lead: Option<(u8, u8)>,
    /// The ids of the clock pin and the data pin of a bit-banged burst, and `None` for the SPI
    /// module's.
    pub bang: Option<[u32; 2]>,
    /// The fewest oscillator cycles between two moves of a bit-banged burst's clock, when it
    /// moved twice.
    pub gap: Option<u64>,
    /// The host sees a bit-banged burst's clock rise at its end, a rise whose bit it holds.
    pub shown_rise: bool,
}

#[derive(Debug)]
pub struct Timeline {
    cpu: Cpu,
    /// Oscillator cycles. Everything up to here is done.
    reached: u64,
    /// Each pin's drive at `reached`.
    drives: [PinDrive; PIN_COUNT],
    /// Drive changes the core made past `reached`: oscillator cycle, pin, drive. Ascending
    /// cycle, and in the order the core made them within one.
    pending: Vec<(u64, u32, PinDrive)>,
    /// Whether a reset holds the chip at `reached`.
    held: bool,
    /// The oscillator cycle `VCC` has been below `VBOT-` for `tBOD` on, where the brown-out
    /// resets the chip unless `VCC` is back before it.
    brown_out: Option<u64>,
    /// Changes of `held` past `reached`: oscillator cycle, and held or not from it. Ascending
    /// cycle, each a change from the one before.
    holds: Vec<(u64, bool)>,
    /// The oscillator cycle of a sample-and-hold the host has not answered.
    sample: Option<u64>,
    /// The oscillator cycle the chip stops at for its refusal: the refusal's own, or the cycle
    /// after the one reached when the core showed it later, as a deferred check does.
    refusal: Option<u64>,
    /// It halted on the refusal.
    refused: bool,
    /// Held SPI bytes whose `SPIF` is past `reached`, in the order they ended.
    spi: VecDeque<HeldByte>,
    /// The burst the bytes up to `reached` built, while no drive has changed since its first.
    burst: Option<SpiBurst>,
    /// The burst the last halt ended, until the host takes it.
    ended: Option<SpiBurst>,
    /// The bus has a target whose `CS` is tied, so a held byte no `CS` pin selected reaches it.
    tied: bool,
    /// The I2C records the last halt ended.
    i2c_ended: Vec<crate::periph::twi::I2cOut>,
    /// The id of the SPI module's `MOSI` on a bus of shift registers, whose change alone ends
    /// no burst, since no target reads it without a clock.
    shift_mosi: Option<u32>,
    /// The held SPI lines' shares, as [`Cpu::hold_shift_spi`] says, before the first of
    /// `share_changes`.
    shares: [f64; 2],
    /// Each change of the shares it knows of, those the host still needs: oscillator cycle,
    /// and the shares from it. Ascending cycle.
    share_changes: Vec<(u64, [f64; 2])>,
    /// The bit-banged buses, once [`Timeline::hold_bang`] held one.
    bangs: Option<Box<Bangs>>,
}

clone_fields!(Timeline {
    cpu,
    reached,
    drives,
    pending,
    held,
    brown_out,
    holds,
    sample,
    refusal,
    refused,
    spi,
    burst,
    ended,
    tied,
    i2c_ended,
    shift_mosi,
    shares,
    share_changes,
    bangs
});

impl Timeline {
    /// A programmed, powered core at oscillator cycle 0. Its ADC asks [`Timeline::sample`] for
    /// every sample-and-hold, and it watches for what the model does not run
    /// ([`Cpu::watch_gaps`]).
    pub fn new(mut cpu: Cpu) -> Timeline {
        cpu.ask_for_samples();
        cpu.watch_gaps();
        let levels = cpu.pin_levels();
        let drives = std::array::from_fn(|pin| levels.drive(pin as u32).unwrap_or(PinDrive::Off));
        let held = cpu.in_reset();
        Timeline {
            cpu,
            reached: 0,
            drives,
            pending: Vec::new(),
            held,
            brown_out: None,
            holds: Vec::new(),
            sample: None,
            refusal: None,
            refused: false,
            spi: VecDeque::new(),
            burst: None,
            ended: None,
            tied: false,
            i2c_ended: Vec::new(),
            shift_mosi: None,
            shares: [0.0; 2],
            share_changes: Vec::new(),
            bangs: None,
        }
    }

    /// Runs from where it reached and stops at the first oscillator cycle in `(reached, limit]`
    /// where a drive changes, the chip goes into or out of a held reset, the ADC samples, a
    /// USART frame's stop bit ends, an SPI burst has sat idle for [`SPI_IDLE_MS`], or the chip
    /// refuses. `None` once everything up to `limit` is done, and always after a refusal. What
    /// the core did past its refusal never shows. Two calls to `l1` then `l2` leave the state
    /// one call to `l2` does.
    pub fn run_until(&mut self, limit: u64) -> Option<Halt> {
        assert!(
            limit >= self.reached,
            "a core runs only past where it reached"
        );
        assert!(
            self.sample.is_none_or(|at| at > self.reached),
            "answer the sample before running on"
        );
        if self.refused {
            self.reached = self.reached.max(limit);
            return None;
        }
        self.ended = None;
        self.i2c_ended.clear();
        if let Some(bangs) = &mut self.bangs {
            bangs.clear_ended();
        }
        let end = limit;
        loop {
            // A brown-out due by the limit lands as an input there does.
            let brown_out = self.brown_out.filter(|&at| at <= end);
            let limit = brown_out.unwrap_or(end);
            let edge = (self.pending.iter())
                .find(|&&(at, pin, _)| !self.waits(at, pin))
                .map(|&(at, _, _)| at);
            let hold = self.holds.first().map(|&(at, _)| at);
            let sent = self.cpu.sent_end_after(self.reached);
            let i2c = self.cpu.i2c_record_due();
            let next = (edge
                .into_iter()
                .chain(hold)
                .chain(self.sample)
                .chain(sent)
                .chain(i2c))
            .chain(self.read_end().or_else(|| self.idle_end()))
            .chain(self.bang_idle_end());
            match next.chain(self.refusal).min() {
                Some(at) if at <= limit => {
                    if at <= self.done() {
                        return Some(self.halt(at));
                    }
                    // The core runs no further than the halt it owes. A held core would
                    // otherwise coast to `limit`, and a release at the halt would start the
                    // time-out from there.
                    self.advance(at);
                    continue;
                }
                _ if self.cpu.is_stopped()
                    || self.refusal.is_some()
                    || (self.cpu.cycles() >= self.cpu.cpu_cycle_of(limit)
                        && self.cpu.gap_pending().is_none_or(|at| at > limit)) =>
                {
                    self.reached = limit;
                    self.gather(limit);
                    // With no brown-out due, the run is at its limit.
                    brown_out?;
                    self.land_brown_out(true);
                    continue;
                }
                _ => {}
            }
            self.advance(limit);
        }
    }

    /// See [`Cpu::power_on`]. Called before the first run. The chip is held from cycle 0, so a
    /// circuit's operating point at t = 0 sees its reset current, and the hold ends where the
    /// start from reset does.
    pub fn power_on(&mut self) {
        assert_eq!(self.reached, 0, "power-on is the start of a run");
        self.cpu.power_on();
        self.held = self.cpu.in_reset();
        self.collect(1);
    }

    /// Each pin's drive, by pin id, at the cycle it reached.
    pub fn drives(&self) -> &[PinDrive; PIN_COUNT] {
        &self.drives
    }

    /// Whether a reset, from power-on, `RESET` or brown-out, holds the chip at the cycle it
    /// reached.
    pub fn held(&self) -> bool {
        self.held
    }

    /// See [`Cpu::ask_reads`].
    pub(crate) fn ask_reads(&mut self, pins: u64) {
        self.cpu.ask_reads(pins);
    }

    /// What the waiting sample-and-hold reads: ADC0 to ADC7 from bit 0, and `AREF` in bit 9.
    pub(crate) fn sampling(&self) -> u32 {
        self.sample.map_or(0, |_| self.cpu.sampling())
    }

    /// The volts of ADC0 to ADC7, `AVCC`, and `AREF` at the halt that asked for them.
    pub fn sample(&mut self, channels: [f32; 8], avcc: f32, aref: f32) {
        assert_eq!(
            self.sample,
            Some(self.reached),
            "a sample arrives at its halt"
        );
        self.sample = None;
        self.cpu.answer_sample(channels, avcc, aref);
    }

    /// A pad's level, from the CPU cycle it reached on, whatever instruction the core ran
    /// across that cycle. The synchronizer times the core's first sight of it. While `PC6` is
    /// `RESET`, low on it holds the chip in reset from the instruction boundary the core is on.
    pub fn set_pad(&mut self, pin: u32, high: bool) {
        self.set_pad_inside(pin, high, false);
    }

    /// [`Self::set_pad`]. With `inside`, the level came after the start of the oscillator cycle
    /// it reached, so a bit the SPI module sampled on that cycle is the one before it. A part
    /// that answers a clock edge in less than a cycle, as a 74HC595's `QH'` does, changes
    /// there.
    pub fn set_pad_inside(&mut self, pin: u32, high: bool, inside: bool) {
        let level = if high { Level::High } else { Level::Low };
        let cycle = self.cpu.cpu_cycle_of(self.reached);
        if !self.cpu.is_reset_pin(pin) {
            let inside = inside || self.cpu.oscillator_cycle_of(cycle) < self.reached;
            self.cpu.drive_pin_at(pin, level, cycle, inside);
        } else if high {
            self.cpu.drive_pin(pin, level);
            self.cpu.release_reset();
        } else {
            self.cpu.pull_reset();
            self.cpu.drive_pin(pin, level);
        }
        self.collect_input();
    }

    /// `VCC` below the brown-out window, from where it reached on. It resets the chip once it
    /// has lasted `tBOD`, 2 µs, and a shorter dip does nothing (Table 29-11, §11.5). A supply
    /// that is low at cycle 0 did not drop there, so the chip starts held. See
    /// [`Cpu::set_brown_out`].
    pub fn set_brown_out(&mut self, low: bool) {
        if low && self.reached > 0 {
            let wait = u64::from(self.cpu.clock_hz()) * crate::fuses::BOD_PULSE_US;
            self.brown_out = Some(self.reached + wait.div_ceil(1_000_000));
            self.cpu.note_low_vcc();
        } else {
            self.land_brown_out(low);
        }
    }

    fn land_brown_out(&mut self, low: bool) {
        self.brown_out = None;
        self.cpu.set_brown_out(low);
        self.collect_input();
    }

    /// `VCC` below `VPOT`, from where it reached on. See [`Cpu::set_power_on_reset`].
    pub fn set_power_on_reset(&mut self, low: bool) {
        self.cpu.set_power_on_reset(low);
        self.collect_input();
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// See [`Cpu::set_temperature_c`]. The sensor's next sample reads it.
    pub fn set_temperature_c(&mut self, celsius: f32) {
        self.cpu.set_temperature_c(celsius);
    }

    /// See [`Cpu::take`].
    pub fn take(&mut self, channel: Channel) -> Option<(u8, u64)> {
        self.cpu.take(channel)
    }

    /// See [`Cpu::take_sent`]. `through` is an oscillator cycle, the time this timeline runs on.
    pub fn take_sent(&mut self, through: u64) -> Option<Sent> {
        self.cpu.take_sent(through)
    }

    /// The SPI burst the last halt ended, once.
    pub fn take_burst(&mut self) -> Option<SpiBurst> {
        self.ended.take()
    }

    /// The bit-banged bursts the last halt ended, once.
    pub fn take_bang_bursts(&mut self) -> Vec<SpiBurst> {
        self.bangs
            .as_mut()
            .map_or_else(Vec::new, |bangs| bangs.take_ended().collect())
    }

    /// Holds a bit-banged bus on clock pin `clock` and data pin `data`, whose targets are shift
    /// registers that take a bit at each rise of the clock, and latch what they hold at a rise
    /// of one of the pins `latch`, as [`crate::bang`] says. `slots` gives the index of the share
    /// each pin's load draws by, as in [`Timeline::shares`], for a pin that feeds a load that
    /// draws from the chip's supply at one level. A pin some bus already holds holds no other.
    pub fn hold_bang(&mut self, [clock, data]: [u32; 2], latch: &[u32], slots: [Option<usize>; 2]) {
        let drives: Vec<PinDrive> = (0..PIN_COUNT as u32).map(|pin| self.tail(pin)).collect();
        (self.bangs.get_or_insert_default()).hold([clock, data], latch, slots, &drives);
    }

    /// The clock and data pin ids of each bit-banged bus [`Timeline::hold_bang`] held.
    pub fn bang_held(&self) -> Vec<[u32; 2]> {
        self.bangs
            .as_ref()
            .map_or_else(Vec::new, |bangs| bangs.held().collect())
    }

    /// The clock and data pin ids of each bit-banged bus that runs as records now: both its
    /// pins drive a level from their port bits, as far as the core has run, and no peripheral,
    /// such as the SPI master, drives either in their place.
    pub fn bang_running(&self) -> Vec<[u32; 2]> {
        let taken = |pin| self.cpu.peripheral_drives(pin);
        self.bangs
            .as_ref()
            .map_or_else(Vec::new, |bangs| bangs.running(taken).collect())
    }

    /// Whether a bit-banged bus with a load that draws runs as records now, as
    /// [`Timeline::bang_running`] says.
    pub fn bang_draws_running(&self) -> bool {
        let taken = |pin| self.cpu.peripheral_drives(pin);
        self.bangs
            .as_ref()
            .is_some_and(|bangs| bangs.draws() && bangs.running(taken).next().is_some())
    }

    /// The levels of the TWI's SCL and SDA on a bus of records, and their changes since before
    /// the last halt.
    pub(crate) fn i2c_lines(&self) -> ([bool; 2], Vec<crate::TwiEdge>) {
        let (levels, edges) = self.cpu.twi().line_edges();
        let ended = self.i2c_ended.iter().flat_map(|out| &out.edges);
        (levels, ended.copied().chain(edges).collect())
    }

    /// The I2C records the last halt ended.
    pub fn i2c_records(&self) -> &[crate::periph::twi::I2cOut] {
        &self.i2c_ended
    }

    /// The targets' answer to the I2C record that reads. See [`Cpu::hold_i2c`].
    pub fn i2c_answered(&mut self, byte: u8) {
        self.cpu.i2c_answered(byte);
    }

    /// The target's answer to the SPI byte that reads, which the last halt ended.
    pub fn spi_answered(&mut self, byte: u8) {
        self.cpu.spi_answered(byte);
    }

    /// The `SPIF` of a held byte that reads, where its burst ends. A `CS` change ended the burst
    /// of any byte before it, so only the oldest byte counts, and no idle bus ends one sooner.
    fn read_end(&self) -> Option<u64> {
        let first = self.spi.front().filter(|byte| byte.reads)?;
        Some(first.end)
    }

    /// See [`Cpu::i2c_records_mut`].
    pub(crate) fn i2c_records_mut(&mut self) -> &mut crate::periph::twi::Records {
        self.cpu.i2c_records_mut()
    }

    /// See [`Twi::lose_target`](crate::periph::twi::Twi::lose_target), on the next cycle.
    pub(crate) fn lose_i2c_target(&mut self, address: u8) -> bool {
        self.cpu.lose_i2c_target(self.next_cycle(), address)
    }

    /// See [`Cpu::hold_i2c`].
    pub fn hold_i2c(&mut self, hold: Option<orbe_mcu::I2cHold>) {
        self.cpu.hold_i2c(hold);
    }

    /// See [`Cpu::hold_spi`]. A burst under way ends at the next drive change as before.
    pub fn hold_spi(&mut self, cs: &[u32], tied: bool, reads: u64) {
        self.tied = tied;
        self.cpu.hold_spi(cs, tied, reads);
    }

    /// See [`Cpu::hold_shift_spi`]. A byte no latch pin selects reaches the targets too, as a
    /// byte on a bus with a tied target does.
    pub fn hold_shift_spi(&mut self, latch: &[u32], draws: [bool; 2]) {
        self.tied = true;
        self.shift_mosi = self.cpu.spi_mosi();
        self.cpu.hold_shift_spi(latch, draws);
    }

    /// The held SPI lines' shares, as [`Cpu::hold_shift_spi`] says: those before the first
    /// change it keeps, and each change, oscillator cycle and the shares from it, ascending. Every
    /// change up to the cycle it reached is there, and those it knows of past it.
    pub fn shares(&self) -> ([f64; 2], &[(u64, [f64; 2])]) {
        (self.shares, &self.share_changes)
    }

    /// The shares of the loads on bit-banged pins, as [`Timeline::shares`] gives the SPI
    /// module's: for each slot [`Timeline::hold_bang`] gave, how much more of the time its pins
    /// spend high in the core than the host shows them, from -1 to 1 per pin. Every change up
    /// to the cycle it reached is there.
    pub fn bang_shares(&self) -> ([f64; 2], &[(u64, [f64; 2])]) {
        self.bangs
            .as_ref()
            .map_or(([0.0; 2], &[]), |bangs| bangs.shares())
    }

    /// Drops the changes of the shares at or before oscillator cycle `through`, which the host
    /// needs no more, keeping the shares they leave.
    pub fn forget_shares(&mut self, through: u64) {
        let due = self.share_changes.partition_point(|&(at, _)| at <= through);
        if let Some(&(_, shares)) = self.share_changes[..due].last() {
            self.shares = shares;
        }
        self.share_changes.drain(..due);
        if let Some(bangs) = &mut self.bangs {
            bangs.forget_shares(through);
        }
    }

    /// See [`Cpu::take_i2c_through`]. `through` is an oscillator cycle.
    pub fn take_i2c_through(&mut self, through: u64) -> Option<I2cStamp> {
        self.cpu.take_i2c_through(through)
    }

    /// The oscillator cycle at and before which the core has made every report. A load the chip
    /// may yet refuse at holds it there, so nothing past the load shows before the refusal.
    fn done(&self) -> u64 {
        if self.cpu.is_stopped() || self.refusal.is_some() {
            return u64::MAX;
        }
        let done = self.cpu.oscillator_cycles();
        self.cpu.gap_pending().map_or(done, |at| done.min(at))
    }

    /// Whether the change of `pin` at `at` waits for the next stop: the last bit a held byte
    /// leaves on `MOSI` of a bus of shift registers, which no target reads without a clock. One
    /// at or before the cycle it reached is such a change that has waited past a run's limit.
    fn waits(&self, at: u64, pin: u32) -> bool {
        Some(pin) == self.shift_mosi
            && (at <= self.reached || self.spi.iter().any(|byte| byte.end == at))
    }

    fn halt(&mut self, at: u64) -> Halt {
        self.gather(at);
        let due = self.pending.partition_point(|&(when, _, _)| when <= at);
        for k in 0..due {
            let pin = self.pending[k].1;
            // A byte its own `CS` changed under reaches no target whole.
            self.spi
                .retain(|byte| byte.cs != Some(pin) || byte.start >= at);
            self.cpu.tear_held_spi(pin, at);
        }
        let moved = self.pending[..due]
            .iter()
            .any(|&(_, pin, _)| Some(pin) != self.shift_mosi);
        let before = self.drives;
        for (_, pin, drive) in self.pending.drain(..due) {
            self.drives[pin as usize] = drive;
        }
        let wait = self.idle_wait();
        if let Some(bangs) = &mut self.bangs
            && let Some(MidBit { cycle, pc }) =
                bangs.halt(at, due > 0, wait, &before, &mut self.drives)
        {
            // The host would see a clock edge the bits already carry, or miss one.
            let what = Refused::Setting {
                peripheral: "GPIO",
                setting: "bang_clock_mid_bit",
            };
            if self.refusal.is_none() {
                self.cpu.refuse_at(what, cycle, pc);
                self.refusal = Some(at);
            }
        }
        let read = self.burst.as_ref().is_some_and(|burst| burst.reads);
        if (moved || read || self.idle_end() == Some(at))
            && let Some(mut burst) = self.burst.take()
        {
            burst.end = at;
            burst.released = burst
                .cs
                .is_some_and(|cs| self.drives[cs as usize] != PinDrive::Low);
            self.ended = Some(burst);
        }
        let due = self.holds.partition_point(|&(when, _)| when <= at);
        if let Some(&(_, held)) = self.holds[..due].last() {
            self.held = held;
        }
        self.holds.drain(..due);
        self.reached = at;
        self.refused = self.refusal == Some(at);
        self.i2c_ended = self.cpu.take_i2c_records(at);
        Halt {
            at,
            sample: self.sample == Some(at),
            refused: self.refused,
            record: self.ended.is_some()
                || self.i2c_ended.iter().any(|out| !out.ops.is_empty())
                || self.bangs.as_ref().is_some_and(|bangs| bangs.has_ended()),
        }
    }

    /// Adds each held byte whose `SPIF` is at or before `through` to the burst on its `CS`. A
    /// byte no `CS` selected reaches only a target whose `CS` is tied, and no target without one.
    fn gather(&mut self, through: u64) {
        let wait = self.idle_wait();
        if let Some(bangs) = &mut self.bangs {
            bangs.gather(through, wait, &self.drives);
        }
        while let Some(byte) = self.spi.front().filter(|byte| byte.end <= through) {
            let byte = *byte;
            self.spi.pop_front();
            if byte.cs.is_none() && !self.tied {
                continue;
            }
            let cs = byte.cs;
            let cycles = byte.end - byte.start;
            match &mut self.burst {
                Some(burst) if burst.cs == cs => {
                    burst.data.push(byte.byte);
                    burst.end = byte.end;
                    burst.byte_cycles = burst.byte_cycles.min(cycles);
                }
                burst => {
                    // Another `CS` went low only through a drive change, which ended the
                    // burst before.
                    debug_assert!(burst.is_none(), "a burst outlived its CS");
                    *burst = Some(SpiBurst {
                        cs,
                        data: vec![byte.byte],
                        start: byte.start,
                        end: byte.end,
                        byte_cycles: cycles,
                        released: false,
                        reads: byte.reads,
                        lead: None,
                        bang: None,
                        gap: None,
                        shown_rise: false,
                    });
                }
            }
        }
    }

    /// The oscillator cycle the burst under way ends at with no drive change: [`SPI_IDLE_MS`]
    /// after its last byte's `SPIF`, where no held byte has started since. The bytes the host
    /// has not gathered yet join it first, each that starts inside the wait of the one before.
    /// `None` with no burst, or while a held byte that started inside the wait is still
    /// shifting, as the wait then runs from its `SPIF`. Every held byte that starts by the
    /// core's cycle is known, so once the core is past the cycle this gives, it is where the
    /// burst goes idle, however the runs were split.
    fn idle_end(&self) -> Option<u64> {
        let wait = self.idle_wait();
        let mut last = self.burst.as_ref().map(|burst| burst.end);
        for byte in &self.spi {
            if byte.cs.is_none() && !self.tied {
                continue;
            }
            if last.is_some_and(|end| byte.start > end + wait) {
                break;
            }
            last = Some(last.map_or(byte.end, |end| end.max(byte.end)));
        }
        let end = last? + wait;
        let shifting = self.cpu.held_spi_since().is_some_and(|start| start <= end);
        (!shifting).then_some(end)
    }

    /// The oscillator cycles of [`SPI_IDLE_MS`].
    fn idle_wait(&self) -> u64 {
        u64::from(self.cpu.clock_hz()) * SPI_IDLE_MS / 1000
    }

    /// The oscillator cycle the first bit-banged burst ends at with no drive change.
    fn bang_idle_end(&self) -> Option<u64> {
        self.bangs
            .as_ref()?
            .idle_end(self.idle_wait(), &self.drives)
    }

    /// The drive the core last reported for `pin`, which the host shows once it reaches it.
    fn tail(&self, pin: u32) -> PinDrive {
        (self.pending.iter().rev())
            .find(|&&(_, held, _)| held == pin)
            .map_or(self.drives[pin as usize], |&(_, _, drive)| drive)
    }

    /// Runs the core at least one step toward `limit`, then files what it reported.
    fn advance(&mut self, limit: u64) {
        let target = self.cpu.cpu_cycle_of(limit).max(self.cpu.cycles() + 1);
        self.cpu.run_to_news(target);
        self.collect(0);
    }

    /// The oscillator cycle the next CPU cycle starts at.
    fn next_cycle(&self) -> u64 {
        (self.cpu).oscillator_cycle_of(self.cpu.cpu_cycle_of(self.reached) + 1)
    }

    /// What an input caused comes at least one CPU cycle after where it reached.
    fn collect_input(&mut self) {
        let next = self.next_cycle();
        self.cpu.cut_i2c_from(next);
        self.collect(next);
    }

    fn collect(&mut self, floor: u64) {
        if self.refusal.is_none()
            && let Some(refusal) = self.cpu.refusal()
        {
            self.refusal = Some(refusal.at.max(self.reached + 1));
        }
        while let Some(byte) = self.cpu.take_held_spi() {
            self.spi.push_back(byte);
        }
        while let Some((at, shares)) = self.cpu.take_spi_share() {
            let at = at.max(floor).max(self.reached + 1);
            match self.share_changes.last_mut() {
                Some(last) if last.0 >= at => *last = (last.0, shares),
                _ => self.share_changes.push((at, shares)),
            }
        }
        while let Some(report) = self.cpu.take_pin() {
            let at = self.cpu.oscillator_cycle_of(report.cycle).max(floor);
            assert!(at > self.reached, "a report after the cycle a host reached");
            let last = self.tail(report.pin);
            let mut changed = false;
            if let Some(bangs) = &mut self.bangs {
                let gpio = report.origin == PinOrigin::Gpio;
                let past = (report.cycle, self.cpu.pc());
                let taken = |pin| self.cpu.peripheral_drives(pin);
                match bangs.collect(at, report.pin, report.drive, gpio, past, taken) {
                    Collected::Shown => {}
                    Collected::Held => continue,
                    Collected::Changed => changed = true,
                }
            }
            if last == report.drive && !changed {
                continue;
            }
            let k = self.pending.partition_point(|&(when, _, _)| when <= at);
            self.pending.insert(k, (at, report.pin, report.drive));
        }
        if self.sample.is_none()
            && let Some(cycle) = self.cpu.sample_due()
        {
            self.sample = Some(self.cpu.oscillator_cycle_of(cycle).max(floor));
        }
        // A reset holds the chip from where the core sits, past the cycle the host reached. A
        // change back on the cycle of the last one cancels it.
        let held = self.cpu.in_reset();
        let last = self.holds.last().map_or(self.held, |&(_, held)| held);
        if held != last {
            let at = self
                .cpu
                .oscillator_cycles()
                .max(floor)
                .max(self.reached + 1)
                .max(self.holds.last().map_or(0, |&(at, _)| at));
            if self.holds.last().is_some_and(|&(when, _)| when == at) {
                self.holds.pop();
            } else {
                self.holds.push((at, held));
            }
        }
    }
}
