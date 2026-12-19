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
//! its last byte, so a target takes every byte the firmware sent, at most that late.

use std::collections::VecDeque;

use crate::periph::spi::HeldByte;
use crate::{Channel, Cpu, I2cStamp, Level, PIN_COUNT, PinDrive, Sent};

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
    /// Prototype. The clock and data pins of a bit-banged burst, `None` for the SPI master's.
    pub bang: Option<(u32, u32)>,
}

/// Prototype. A bit-banged bus whose clock and data pins the host holds at their last level
/// while the core toggles them between high and low. Each clock rise takes the data pin's level
/// as a bit, and the whole bytes up to a drive change on any other pin go as one burst.
#[derive(Clone, Debug)]
struct Bang {
    pins: [u32; 2],
    /// The core's levels on the clock and the data pin, as far as gathered.
    level: [bool; 2],
    /// The core's levels after the last report collected.
    tail: [bool; 2],
    /// Reports past what was gathered: cycle, clock or data, level, and whether the host took it
    /// as a drive change.
    queue: VecDeque<(u64, usize, bool, bool)>,
    /// The bits of the burst under way, oldest first, and the cycle of its first clock rise.
    bits: Vec<bool>,
    start: u64,
    last_rise: Option<u64>,
    /// The shortest cycles between two clock rises in the burst.
    period: u64,
    /// The burst the last halt ended, until the host takes it.
    ended: Option<SpiBurst>,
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
    /// Prototype. The bit-banged bus the host holds.
    bang: Option<Box<Bang>>,
}

clone_fields!(Timeline {
    cpu,
    reached,
    drives,
    pending,
    held,
    holds,
    sample,
    refusal,
    refused,
    spi,
    burst,
    ended,
    tied,
    bang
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
            holds: Vec::new(),
            sample: None,
            refusal: None,
            refused: false,
            spi: VecDeque::new(),
            burst: None,
            ended: None,
            tied: false,
            bang: None,
        }
    }

    /// Prototype. Holds `clock` and `data` at their last levels while the core toggles them
    /// between high and low, and sends what they carry as bursts, as [`Bang`] says.
    pub fn hold_bang(&mut self, clock: u32, data: u32) {
        self.bang = Some(Box::new(Bang {
            pins: [clock, data],
            level: [false; 2],
            tail: [false; 2],
            queue: VecDeque::new(),
            bits: Vec::new(),
            start: 0,
            last_rise: None,
            period: u64::MAX,
            ended: None,
        }));
    }

    /// Prototype. The bit-banged burst the last halt ended, once.
    pub fn take_bang_burst(&mut self) -> Option<SpiBurst> {
        self.bang.as_mut()?.ended.take()
    }

    /// Runs from where it reached and stops at the first oscillator cycle in `(reached, limit]`
    /// where a drive changes, the chip goes into or out of a held reset, the ADC samples, a
    /// USART frame's stop bit ends, an SPI burst has sat idle for [`SPI_IDLE_MS`], or the chip
    /// refuses. `None` once everything up to `limit`
    /// is done, and always after a refusal. What the core did past its refusal never shows.
    /// Two calls to `l1` then `l2` leave the state one call to `l2` does.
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
        loop {
            let edge = self.pending.first().map(|&(at, _, _)| at);
            let hold = self.holds.first().map(|&(at, _)| at);
            let sent = self.cpu.sent_end_after(self.reached);
            let next = (edge.into_iter().chain(hold).chain(self.sample).chain(sent))
                .chain(self.idle_end());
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
                    return None;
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
        let level = if high { Level::High } else { Level::Low };
        let cycle = self.cpu.cpu_cycle_of(self.reached);
        if !self.cpu.is_reset_pin(pin) {
            self.cpu.drive_pin_at(pin, level, cycle);
        } else if high {
            self.cpu.drive_pin(pin, level);
            self.cpu.release_reset();
        } else {
            self.cpu.pull_reset();
            self.cpu.drive_pin(pin, level);
        }
        self.collect_input();
    }

    /// `VCC` below the brown-out window, from where it reached on. See [`Cpu::set_brown_out`].
    pub fn set_brown_out(&mut self, low: bool) {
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

    /// See [`Cpu::hold_spi`]. A burst under way ends at the next drive change as before.
    pub fn hold_spi(&mut self, cs: &[u32], tied: bool) {
        self.tied = tied;
        self.cpu.hold_spi(cs, tied);
    }

    /// See [`Cpu::spi_edges`].
    pub fn spi_edges(&mut self, on: bool) {
        self.cpu.spi_edges(on);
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
        for (_, pin, drive) in self.pending.drain(..due) {
            self.drives[pin as usize] = drive;
        }
        let idle = self.idle_end() == Some(at);
        let had_due = due > 0;
        if (due > 0 || idle)
            && let Some(mut burst) = self.burst.take()
        {
            burst.end = at;
            burst.released = burst
                .cs
                .is_some_and(|cs| self.drives[cs as usize] != PinDrive::Low);
            self.ended = Some(burst);
        }
        if let Some(bang) = &mut self.bang {
            bang.ended = None;
            if had_due && bang.bits.len() >= 8 {
                let whole = bang.bits.len() / 8 * 8;
                if whole != bang.bits.len() && std::env::var_os("ORBE_SHIFT_DEBUG").is_some() {
                    eprintln!(
                        "orbe-proto: a bit-banged burst ends with {} bits over a byte",
                        bang.bits.len() - whole
                    );
                }
                let data: Vec<u8> = bang.bits[..whole]
                    .chunks(8)
                    .map(|bits| bits.iter().fold(0u8, |byte, &bit| (byte << 1) | u8::from(bit)))
                    .collect();
                bang.bits.drain(..whole);
                let period = if bang.period == u64::MAX { 16 } else { bang.period };
                bang.ended = Some(SpiBurst {
                    cs: None,
                    data,
                    start: bang.start,
                    end: at,
                    byte_cycles: period * 8,
                    released: false,
                    bang: Some((bang.pins[0], bang.pins[1])),
                });
                bang.period = u64::MAX;
                bang.last_rise = None;
                // The data pin shows where the core left it, as a pin with no clock edge.
                let data_pin = bang.pins[1] as usize;
                if matches!(self.drives[data_pin], PinDrive::High | PinDrive::Low) {
                    self.drives[data_pin] = if bang.level[1] {
                        PinDrive::High
                    } else {
                        PinDrive::Low
                    };
                }
                let clock_pin = bang.pins[0] as usize;
                let held = self.drives[clock_pin] == PinDrive::High;
                if held != bang.level[0] && std::env::var_os("ORBE_SHIFT_DEBUG").is_some() {
                    eprintln!("orbe-proto: a bit-banged clock idles away from its held level");
                }
            }
        }
        let bang_record = self.bang.as_ref().is_some_and(|bang| bang.ended.is_some());
        let due = self.holds.partition_point(|&(when, _)| when <= at);
        if let Some(&(_, held)) = self.holds[..due].last() {
            self.held = held;
        }
        self.holds.drain(..due);
        self.reached = at;
        self.refused = self.refusal == Some(at);
        Halt {
            at,
            sample: self.sample == Some(at),
            refused: self.refused,
            record: self.ended.is_some() || bang_record,
        }
    }

    /// Adds each held byte whose `SPIF` is at or before `through` to the burst on its `CS`. A
    /// byte no `CS` selected reaches only a target whose `CS` is tied, and no target without one.
    fn gather(&mut self, through: u64) {
        if let Some(bang) = &mut self.bang {
            while let Some(&(at, which, level, real)) =
                bang.queue.front().filter(|&&(at, ..)| at <= through)
            {
                bang.queue.pop_front();
                let rise = which == 0 && level && !bang.level[0];
                bang.level[which] = level;
                if rise && !real {
                    if bang.bits.is_empty() {
                        bang.start = at;
                    }
                    if let Some(last) = bang.last_rise {
                        bang.period = bang.period.min(at - last);
                    }
                    bang.last_rise = Some(at);
                    bang.bits.push(bang.level[1]);
                }
            }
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
                        bang: None,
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
        let wait = u64::from(self.cpu.clock_hz()) * SPI_IDLE_MS / 1000;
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

    /// Runs the core at least one step toward `limit`, then files what it reported.
    fn advance(&mut self, limit: u64) {
        let target = self.cpu.cpu_cycle_of(limit).max(self.cpu.cycles() + 1);
        self.cpu.run_to_news(target);
        self.collect(0);
    }

    /// What an input caused comes at least one CPU cycle after where it reached.
    fn collect_input(&mut self) {
        let next = self.cpu.cpu_cycle_of(self.reached) + 1;
        self.collect(self.cpu.oscillator_cycle_of(next));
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
        while let Some(report) = self.cpu.take_pin() {
            let at = self.cpu.oscillator_cycle_of(report.cycle).max(floor);
            assert!(at > self.reached, "a report after the cycle a host reached");
            if let Some(bang) = &mut self.bang
                && let Some(which) = bang.pins.iter().position(|&pin| pin == report.pin)
            {
                let host = self
                    .pending
                    .iter()
                    .rev()
                    .find(|&&(_, pin, _)| pin == report.pin)
                    .map_or(self.drives[report.pin as usize], |&(_, _, drive)| drive);
                let level = matches!(report.drive, PinDrive::High);
                let level_drive = matches!(report.drive, PinDrive::High | PinDrive::Low);
                let host_level = matches!(host, PinDrive::High | PinDrive::Low);
                let captured = level_drive && host_level;
                if captured {
                    if bang.tail[which] != level {
                        bang.tail[which] = level;
                        bang.queue.push_back((at, which, level, false));
                    }
                    continue;
                }
                bang.tail[which] = level;
                bang.queue.push_back((at, which, level, true));
            }
            let last = self
                .pending
                .iter()
                .rev()
                .find(|&&(_, pin, _)| pin == report.pin)
                .map_or(self.drives[report.pin as usize], |&(_, _, drive)| drive);
            if last == report.drive {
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
