//! What the cores' buses reach: the memories, and the registers by part of the chip.
//!
//! A register that no model keeps ends the run and names its part, so a sketch never runs on
//! past a wrong answer. An address that no memory and no register answers to does the same,
//! outside the four regions IDF closes at boot, where the access raises the exception the chip
//! raises (`esp_cpu_configure_region_protection`, IDF v5.5.5,
//! `components/esp_hw_support/port/esp32/cpu_region_protect.c`).

use std::collections::VecDeque;
use std::sync::Arc;

use orbe_xtensa::{Bus, Cause, Cycle, Exit, PagedRam, Unimplemented, Width};

use super::adc::{self, Adc};
use super::aes::{self, Aes};
use super::analog::{self, Analog};
use super::blocks::{self, Refused};
use super::buses::{self, Buses, Reach};
use super::dport::{self, Dport};
use super::efuse::{self, Efuse, Revision};
use super::flash::{self, Flash};
use super::i2c;
use super::kept::{self, Kept};
use super::matrix::{Levels, Matrix};
use super::memory::{self, Memory, Place};
use super::motor;
use super::outputs::{self, NEVER, Outputs};
use super::pcnt;
use super::pins::{self, Holds, Pins, UART_SIGNALS};
use super::records::Record;
use super::rom::Rom;
use super::rsa::{self, Rsa};
use super::rtc::{self, ResetCause, Rtc};
use super::sensors::Sensors;
use super::sha::{self, Sha};
use super::timers::{self, Group};
use super::uart::{self, Clocks, Uart};
use super::wifi;
use crate::ahead::{Chip, Stretch, part};
use crate::host::{panicked, recorded_cause};
use crate::s3::clock::{CpuClock, Source, XTAL};
use crate::s3::i2c::Armed;
use crate::s3::rng::{RNG_EN, Rng};
use crate::s3::wifi::{Heard, Radio, Received, Store};
use crate::s3::{CoreId, FlashRefusal, PadDrive, Tick};
use crate::sleep::{self, Sleeping};

/// Why a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It reached for something the model does not do.
    Refused(Refused),
    /// It reached for this address, where the chip has no memory and no register.
    NoAnswer(u32),
    /// It sent the flash a command the model does not run, or read the flash while a program or
    /// an erase was under way.
    Flash(FlashRefusal),
    /// It read this address in flash while its cache was off.
    CacheOff(u32),
    /// It read this address in a flash window, where its map has no page.
    Unmapped(u32),
    /// Its next instruction needs behavior the core does not model.
    Core(Unimplemented),
}

impl From<Refused> for Why {
    fn from(refused: Refused) -> Why {
        Why::Refused(refused)
    }
}

impl From<FlashRefusal> for Why {
    fn from(refusal: FlashRefusal) -> Why {
        Why::Flash(refusal)
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Refused(refused) => refused.fmt(f),
            Why::NoAnswer(address) => {
                write!(f, "no memory and no register answers at {address:#010x}")
            }
            Why::Flash(refusal) => write!(f, "the flash does not run this: {refusal:?}"),
            Why::CacheOff(address) => {
                write!(
                    f,
                    "flash read at {address:#010x} while the CPU's cache is off"
                )
            }
            Why::Unmapped(address) => {
                write!(f, "flash read at {address:#010x}, where no page is mapped")
            }
            Why::Core(missing) => missing.fmt(f),
        }
    }
}

/// What a pad with a net does to it from a tick on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadChange {
    pub at: Tick,
    pub pad: u8,
    pub drive: PadDrive,
    /// How many times its drive strength is halved from the strongest, 0 where it does not drive.
    pub weaker: u8,
}

#[derive(Clone, Debug)]
pub(crate) struct Soc {
    pub(crate) memory: Memory,
    pub(crate) clock: CpuClock,
    pub(crate) dport: Dport,
    pub(crate) flash: Flash,
    aes: Aes,
    rsa: Rsa,
    sha: Sha,
    pub(crate) rtc: Rtc,
    kept: Kept,
    pub(crate) efuse: Efuse,
    rng: Rng,
    pub(crate) adc: Adc,
    analog: Analog,
    /// The Wi-Fi radio, on a chip built with it.
    radio: Option<Box<Radio>>,
    /// The chip's readings of itself, which its radio's PHY makes too.
    sensors: Option<Sensors>,
    timers: [Group; 2],
    pub(crate) pins: Pins,
    matrix: Matrix,
    pub(crate) uarts: [Uart; 3],
    /// The tick of the UARTs' next step.
    uart_next: Tick,
    outputs: Outputs,
    pub(crate) buses: Buses,
    /// The tick through which every part but the buses has run.
    pub(super) parts: Tick,
    /// The pads with a net, and what the run was last told each drives.
    pads: u64,
    shown: [(PadDrive, u8); 40],
    /// The changes of those pads' drives the run has not told yet.
    pub(crate) changes: VecDeque<PadChange>,
    /// Whether the run halts where a byte a UART sent ends, and the ends it has not told yet.
    pub(crate) hears: bool,
    pub(crate) ended: VecDeque<Tick>,
    /// The next change of those drives, as the run was last told.
    promised: Tick,
    /// Whether the run follows what the chip draws, so [`Soc::redraw`] keeps a tick.
    pub(crate) draws: bool,
    /// The first tick at which what it draws may have changed since the run last looked.
    pub(crate) redrawn: Option<Tick>,
    /// How many programs have started after a crash, and taken its record away.
    pub(crate) starts: u32,
    /// The cycle of the clock's last change.
    clock_since: Cycle,
    /// The latest tick a peripheral saw. A later access is never earlier.
    latest: Tick,
    /// A CPU cycle after each core's last store that changed a pad, the soonest its next one lands.
    apart: [Tick; 2],
    /// The step just run may have changed what a core may do or what the other core sees. The
    /// scheduler takes it.
    pub(crate) steer: bool,
    /// The CPUs that step reset, the PRO CPU's first.
    pub(crate) core_resets: [bool; 2],
    /// The reset of the whole chip that step asked for.
    pub(crate) chip_reset: Option<ResetCause>,
    /// The sleep that step asked for, deep or light.
    pub(crate) sleep_asked: Option<bool>,
    /// The run wants the cores to return before their next step.
    pub(crate) asks: bool,
    /// Why the step just run ended the run.
    pub(crate) fault: Option<Why>,
}

/// The step a core is in, as its bus sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub(crate) core: CoreId,
    /// The start of the step.
    pub(crate) start: Cycle,
    /// Whether the other core is parked, so a store it may see wakes it.
    pub(crate) other_sleeps: bool,
    /// The other core's wake while it is parked, past every cycle otherwise.
    pub(crate) other_wakes: Cycle,
    /// The address of the RAM word the other core spins on while it is parked there.
    pub(crate) watched: Option<u32>,
}

impl Soc {
    /// The chip's parts at power-on, with a net on each pad of `nets`.
    pub(crate) fn new(rom: Rom, flash: Flash, revision: Revision, nets: &[u8]) -> Soc {
        let pins = Pins::new();
        Soc {
            memory: Memory::new(rom),
            clock: CpuClock::new(RESET_CLOCK),
            dport: Dport::default(),
            flash,
            aes: Aes::default(),
            rsa: Rsa::default(),
            sha: Sha::default(),
            rtc: Rtc::new(Tick(0)),
            kept: Kept::new(),
            efuse: Efuse::new(revision),
            rng: Rng::new(RESET_CLOCK.apb()),
            adc: Adc::new(),
            analog: Analog::default(),
            radio: None,
            sensors: None,
            timers: [0, 1].map(|index| Group::new(index, Tick(0), RESET_CLOCK.apb())),
            shown: std::array::from_fn(|pad| (pins.drive(pad as u8), pins.weaker(pad as u8))),
            pins,
            matrix: Matrix::default(),
            uarts: [0, 1, 2].map(|index| Uart::new(index, RESET_CLOCKS)),
            uart_next: NEVER,
            outputs: Outputs::new(RESET_CLOCKS),
            buses: Buses::new(RESET_CLOCK.apb()),
            parts: Tick(0),
            pads: nets.iter().fold(0, |pads, pad| pads | 1 << pad),
            changes: VecDeque::new(),
            hears: false,
            ended: VecDeque::new(),
            promised: NEVER,
            draws: false,
            redrawn: None,
            starts: 0,
            clock_since: Cycle(0),
            latest: Tick(0),
            apart: [Tick(0); 2],
            steer: false,
            core_resets: [false; 2],
            chip_reset: None,
            sleep_asked: None,
            asks: false,
            fault: None,
        }
    }

    /// Resets what `cause` resets, from cycle `at` on. No reset clears SRAM or the RTC memories
    /// ("Reset and Clock" in the reference manual), and a deep sleep takes SRAM's power in
    /// [`Soc::fall_asleep`]. The RTC's registers go with the RTC watchdog's last stage and with
    /// power-on.
    ///
    /// Every watchdog that has run out by then is part of this one reset, and none is due as the
    /// chip leaves it. Returns the reset's cause, which is `cause` unless the RTC watchdog resets
    /// the RTC domain too.
    pub(crate) fn reset(&mut self, cause: ResetCause, at: Cycle) -> ResetCause {
        let now = self.stamp(at);
        self.cut(now);
        let cause = match self.rtc.resets_at() {
            Some((due, ResetCause::RtcWatchdogRtc)) if due <= now => ResetCause::RtcWatchdogRtc,
            _ => cause,
        };
        self.clock.switch(at.max(self.clock_since), RESET_CLOCK);
        self.clock_since = at.max(self.clock_since);
        self.redraw(now);
        self.dport = Dport::default();
        self.flash.reset(now);
        self.aes = Aes::default();
        self.rsa = Rsa::default();
        self.sha = Sha::default();
        self.analog = Analog::default();
        self.rng.reclock(now, RESET_CLOCK.apb());
        self.efuse.reset();
        self.timers = [0, 1].map(|index| Group::new(index, now, RESET_CLOCK.apb()));
        let rtc = cause == ResetCause::RtcWatchdogRtc;
        self.pins.reset(rtc);
        self.matrix = Matrix::default();
        self.uarts.iter_mut().for_each(|uart| {
            uart.reclock(now, RESET_CLOCKS);
            uart.reset();
        });
        let outputs = std::mem::replace(&mut self.outputs, Outputs::new(RESET_CLOCKS));
        self.outputs.whole = outputs.whole;
        let buses = Buses::new(RESET_CLOCK.apb());
        let old = std::mem::replace(&mut self.buses, buses);
        (self.buses.whole, self.buses.armed, self.buses.told) = (old.whole, old.armed, old.told);
        self.watch(now);
        self.kept.reset(rtc);
        if self.radio.is_some() {
            self.use_radio(now);
        }
        self.starts += u32::from(rtc);
        self.rtc.reset_core(now);
        if rtc {
            let under = self.rtc.under();
            self.rtc = Rtc::new(now);
            self.rtc.supply(now, under);
            self.adc = Adc::new();
        }
        for id in [CoreId::Pro, CoreId::App] {
            self.rtc.note_reset(id, cause);
        }
        cause
    }

    /// The clock the registers select for the CPUs.
    fn source(&self) -> Result<Source, Refused> {
        let refused = |what| Err(Refused::Setting("the CPU clock", what));
        match (
            self.rtc.cpu_clock(),
            self.dport.cpu_period(),
            self.analog.pll(),
        ) {
            (0, ..) => {
                let divider = self.kept.read(kept::SYSCLK_CONF).expect("a kept register") & 0x3ff;
                Ok(Source::Xtal(divider + 1))
            }
            (1, ..) if !self.rtc.pll_powered() => refused("the PLL with its power off"),
            (1, 0, Some(320)) => Ok(Source::Pll(80)),
            (1, 1, Some(320)) => Ok(Source::Pll(160)),
            (1, 2, Some(480)) => Ok(Source::Pll(240)),
            (1, ..) => refused("a rate the PLL's setting does not give"),
            (2, ..) => refused("the 8 MHz oscillator"),
            _ => refused("the audio PLL"),
        }
    }

    /// The UARTs' and the LED PWM's two source clocks, with `REF_TICK` as `SYSCON_XTAL_TICK_CONF_REG` or
    /// `SYSCON_PLL_TICK_CONF_REG` divides the APB clock into it.
    fn part_clocks(&self) -> Clocks {
        let apb = self.clock.source.apb();
        let divider = match self.clock.source {
            Source::Xtal(_) => self.kept.read(kept::XTAL_TICK_CONF),
            Source::Pll(_) => self.kept.read(kept::PLL_TICK_CONF),
        };
        let divider = u64::from(divider.expect("a kept register") & 0xff) + 1;
        Clocks {
            apb,
            ref_tick: apb * divider,
        }
    }

    /// Follows a store that may have changed the CPU clock, from the store's cycle on.
    fn reclock(&mut self, cycle: Cycle, now: Tick) -> Result<(), Why> {
        let source = self.source()?;
        for (unit, base) in motor::BASES.into_iter().enumerate() {
            if source != self.clock.source && self.outputs.motor.counts(unit) {
                let what = "a change of the CPU clock while a timer counts";
                return Err(Refused::Setting(blocks::part(base), what).into());
            }
        }
        self.switch(source, cycle, now);
        let clocks = self.part_clocks();
        for uart in &mut self.uarts {
            uart.reclock(now, clocks);
        }
        self.outputs.reclock(now, clocks)?;
        self.buses.reclock(now, clocks.apb)?;
        self.follow(now);
        self.route(now);
        Ok(())
    }

    fn switch(&mut self, source: Source, cycle: Cycle, now: Tick) {
        if source == self.clock.source {
            return;
        }
        let since = cycle.max(self.clock_since);
        if source.apb() != self.clock.source.apb() {
            for group in &mut self.timers {
                group.reclock(now, source.apb());
            }
            self.rng.reclock(now, source.apb());
        }
        self.clock.switch(since, source);
        self.clock_since = since;
        self.redraw(now);
        self.steer = true;
        self.asks = true;
    }

    /// Carries the levels of the parts and the pads to each other at `now`, and notes each new
    /// drive of a pad with a net. A step of a bus may come at a tick the other parts have passed,
    /// and they take its levels at theirs.
    fn route(&mut self, now: Tick) {
        let parts = now.max(self.parts);
        for (uart, signal) in self.uarts.iter_mut().zip(UART_SIGNALS) {
            uart.carry(parts, self.pins.carried(signal));
            self.pins.set_signal(signal, uart.txd());
        }
        for (index, uart) in self.uarts.iter_mut().enumerate() {
            uart.note(parts, self.pins.rxd(index));
        }
        self.outputs.hear(&self.pins, parts);
        self.buses.hear(&self.pins, now);
        self.gather();
        let next = self.uarts.iter().filter_map(Uart::next_event).min();
        self.uart_next = next.unwrap_or(NEVER);
        for pad in pins::pads(self.pads) {
            let (drive, weaker) = (self.pins.drive(pad as u8), self.pins.weaker(pad as u8));
            if std::mem::replace(&mut self.shown[pad], (drive, weaker)) != (drive, weaker) {
                self.buses.tell(now, pad);
                let (at, pad) = (now, pad as u8);
                let after = self.changes.partition_point(|change| change.at <= at);
                let change = PadChange {
                    at,
                    pad,
                    drive,
                    weaker,
                };
                self.changes.insert(after, change);
                self.asks = true;
            }
        }
        self.asks |= !self.buses.told.is_empty();
    }

    /// Takes the RMT sends told whole that have ended.
    fn gather(&mut self) {
        for train in self.outputs.told.drain(..) {
            buses::keep(&mut self.buses.told, Record::Pulses(train));
        }
    }

    /// Tells what is being sent whole as far as it went by `now`.
    pub(crate) fn cut(&mut self, now: Tick) {
        self.buses.tell(now, 0);
        self.outputs.cut(now);
        self.gather();
    }

    /// Brings the waveforms to `now`, on the pads that something watches.
    fn follow(&mut self, now: Tick) {
        self.outputs.follow(&mut self.pins, now);
        self.recall();
    }

    /// Looks again at which waveforms reach a pad that something watches.
    fn watch(&mut self, now: Tick) {
        let inputs = self.outputs.inputs() | buses::INPUTS;
        let heard = self.pins.heard(inputs);
        let others = self.pins.heard(self.outputs.inputs());
        self.outputs.watch(&mut self.pins, self.pads, heard, now);
        (self.buses).watch(&mut self.pins, self.pads, heard, others, now);
        self.recall();
        self.route(now);
    }

    /// Calls the cores back for a change nearer than the one the run was told of, since it goes
    /// that far.
    fn recall(&mut self) {
        self.asks |= self.next_change() < self.promised;
    }

    /// Runs the peripherals' own steps through `now`.
    fn run_parts(&mut self, now: Tick) {
        if self.uart_next.min(self.outputs.next).min(self.buses.next) > now {
            self.parts = self.parts.max(now);
            return;
        }
        self.run_buses_to(now, now);
    }

    /// Runs the peripherals' own steps through `now`, and the buses' through `end` or to the first
    /// change of a pad the run has yet to tell of.
    fn run_buses_to(&mut self, now: Tick, end: Tick) {
        loop {
            let bus = self.buses.next;
            let waits = (self.changes.front()).is_some_and(|change| change.at <= bus);
            let bus = if bus > end || waits { NEVER } else { bus };
            let at = self.uart_next.min(self.outputs.next).min(bus);
            if at > now {
                break;
            }
            if bus == at {
                self.buses.step(&mut self.pins, &mut self.memory);
            }
            if self.outputs.next == at {
                self.follow(at);
            }
            for uart in &mut self.uarts {
                if uart.next_event().is_some_and(|next| next <= at) && uart.step(at) && self.hears {
                    self.ended.push_back(at);
                    self.asks = true;
                }
            }
            self.route(at);
        }
        self.parts = self.parts.max(now);
    }

    /// The next tick at which a peripheral may change a pad with a net, or tell of a transfer or of
    /// a byte sent.
    fn next_change(&self) -> Tick {
        let ends = self.uarts.iter().filter_map(Uart::sent_at);
        let ended = ends.filter(|_| self.hears).min().unwrap_or(NEVER);
        if self.pads == 0 {
            return ended;
        }
        let reaches = |signal| self.pins.route(signal) & self.pads != 0;
        let sending = (self.uarts.iter().zip(UART_SIGNALS)).filter(|&(_, signal)| reaches(signal));
        let uarts = sending.filter_map(|(uart, _)| uart.next_edge()).min();
        let outputs = self.outputs.next_change(&self.pins, self.pads);
        let buses = self.buses.next_change(&self.pins, self.pads);
        uarts.unwrap_or(NEVER).min(outputs).min(buses).min(ended)
    }

    /// The next tick at which a pad with a net may change, for a run that goes no further.
    pub(crate) fn promise(&mut self) -> Tick {
        self.promised = self.next_change();
        self.promised
    }

    /// Has the SPI transfers whose clock is on a pad of `clocks` told whole. `frames` has the pads
    /// that hold a CS or a reset of a part they go to.
    pub(crate) fn tell_transfers(&mut self, whole: [u64; 3]) {
        self.buses.whole = whole;
        self.watch(self.latest);
    }

    /// Has an RMT send to a pad of `pads` told whole.
    pub(crate) fn tell_pulses(&mut self, pads: u64) {
        self.outputs.whole = pads;
        self.watch(self.latest);
    }

    /// Has the I2C buses of `armed` told by their events.
    pub(crate) fn hold_i2c(&mut self, armed: Armed) {
        self.buses.armed = Some(Arc::new(armed));
        self.watch(self.latest);
    }

    /// Has every I2C bus move its pads from now on, unless one is in a transfer.
    pub(crate) fn drop_i2c(&mut self) {
        if self.buses.armed.is_some() && !self.buses.in_transfer() {
            self.buses.armed = None;
            self.watch(self.latest);
        }
    }

    /// Sets the level of `pad`'s net from `at` on, or from the last tick a part of the chip saw.
    pub(crate) fn input(&mut self, at: Tick, pad: u8, level: bool) {
        self.latest = self.latest.max(at);
        self.run_buses_to(self.latest, at);
        self.pins.set_net(pad, level);
        self.route(at);
    }

    /// The supply stands under the brown-out levels of `under` from `at` on, as
    /// [`Soc::input`] takes a level.
    pub(crate) fn supply(&mut self, at: Tick, under: u8, asleep: bool) {
        if asleep {
            return self.rtc.supply(at, under);
        }
        self.latest = self.latest.max(at);
        self.run_buses_to(self.latest, at);
        self.rtc.supply(self.latest, under);
    }

    /// Gives the chip its Wi-Fi radio, as it powers up at `now`.
    pub(crate) fn use_radio(&mut self, now: Tick) {
        let rtc = |register| self.kept.read(register).expect("a kept register");
        self.radio = Some(Box::new(wifi::radio(now, rtc)));
        self.analog = Analog::new(true);
        self.sensors = Some(Sensors::default());
    }

    /// The Wi-Fi radio, on a chip built with it.
    pub(crate) fn radio(&self) -> Option<&Radio> {
        self.radio.as_deref()
    }

    pub(crate) fn radio_mut(&mut self) -> Option<&mut Radio> {
        self.radio.as_deref_mut()
    }

    /// The radio hears `frame`, which ended at `now`, and writes what it received into SRAM.
    /// It returns whether the MAC acknowledges it, or the setting it refused.
    pub(crate) fn hear(&mut self, now: Tick, frame: Heard<'_>) -> Result<bool, &'static str> {
        let Some(radio) = self.radio.as_deref_mut() else {
            return Ok(false);
        };
        match radio.hear(now, frame, sram_byte(&self.memory)) {
            Received::Missed => Ok(false),
            Received::Refused(setting) => Err(setting),
            Received::Kept { writes, ack } => {
                for (at, bytes) in writes {
                    for (at, byte) in (at..).zip(bytes) {
                        let place = sram(at).ok_or("rx_buffer")?;
                        self.memory.write(place, Width::Byte, byte.into());
                    }
                }
                Ok(ack)
            }
        }
    }

    /// What the chip draws may have changed at `at`.
    pub(crate) fn redraw(&mut self, at: Tick) {
        if self.draws {
            self.redrawn = Some(self.redrawn.map_or(at, |first| first.min(at)));
        }
    }

    pub(crate) fn drive(&self, pad: u8) -> PadDrive {
        self.pins.drive(pad)
    }

    pub(crate) fn weaker(&self, pad: u8) -> u8 {
        self.pins.weaker(pad)
    }

    /// When the program first read `pad` since the pad last stopped driving and pulling.
    pub(crate) fn off_read(&self, pad: u8) -> Option<Tick> {
        self.pins.off_read(pad)
    }

    pub(crate) fn spi_clock_pads(&self) -> u64 {
        self.pins.routed(super::spi::OUTPUTS[0][0]) | self.pins.routed(super::spi::OUTPUTS[1][0])
    }

    /// The parts at power-on, with the ROM, the flash's bytes and what the host set as they are.
    pub(crate) fn cold(&self) -> Soc {
        let flash = Flash::new(self.flash.image().into()).expect("a flash the chip started from");
        let rom = self.memory.rom_image().clone();
        let mut soc = Soc::new(rom, flash, self.efuse.revision(), &[]);
        soc.efuse = self.efuse.clone();
        soc.efuse.reset();
        soc.pads = self.pads;
        soc.hears = self.hears;
        soc.draws = self.draws;
        soc.buses.whole = self.buses.whole;
        soc.buses.armed = self.buses.armed.clone();
        soc.outputs.whole = self.outputs.whole;
        soc
    }

    /// Takes `other`'s bookkeeping: the code's id, and what the last slice of a run was told, which
    /// only ends a slice early. A run split at other limits holds others.
    pub(crate) fn take_bookkeeping(&mut self, other: &Soc) {
        self.memory.code.take_id(&other.memory.code);
        self.promised = other.promised;
    }

    /// The first tick at which a watchdog resets the chip, if nothing feeds it.
    pub(crate) fn resets_at(&self) -> Option<(Tick, ResetCause)> {
        let timers = self.timers.iter().filter_map(Group::resets_at);
        timers.chain(self.rtc.resets_at()).min_by_key(|&(at, _)| at)
    }

    /// Why IDF recorded that it resets the chip.
    pub(crate) fn recorded(&self) -> Option<crate::s3::ResetCause> {
        recorded_cause(self.kept.read(kept::STORE6))
    }

    /// Whether timer group 1's watchdog, IDF's interrupt watchdog, raised its interrupt with no
    /// feed since. IDF's handler clears the interrupt before it knows whether a CPU is stuck, and
    /// feeds the watchdog when none is.
    pub(crate) fn interrupt_watchdog(&self) -> bool {
        self.timers[1].dog_unfed()
    }

    /// Whether the RTC controller stalls `id`.
    pub(crate) fn stalled(&self, id: CoreId) -> bool {
        self.rtc.stalled(id)
    }

    /// Whether something holds `id`.
    pub(crate) fn held(&self, id: CoreId) -> bool {
        self.rtc.stalled(id) || (id == CoreId::App && !self.dport.app.runs())
    }

    /// The tick of core cycle `cycle`. A core may stand a few cycles before the other's store
    /// that changed the clock, which is the change's tick.
    pub(crate) fn time(&self, cycle: Cycle) -> Tick {
        self.clock.tick(cycle.max(self.clock_since))
    }

    /// [`Soc::time`] for a peripheral, never before the latest one given.
    fn tick(&self, cycle: Cycle) -> Tick {
        self.time(cycle).max(self.latest)
    }

    /// [`Soc::tick`] for an access that later ones may not come before.
    fn stamp(&mut self, cycle: Cycle) -> Tick {
        self.latest = self.tick(cycle);
        self.latest
    }

    /// Brings what counts by itself to core cycle `cycle`.
    pub(crate) fn settle(&mut self, cycle: Cycle) {
        let now = self.tick(cycle);
        for group in &mut self.timers {
            group.settle(now);
        }
        self.rtc.settle(now);
        self.run_parts(now);
    }

    fn levels(&mut self, now: Tick) -> Levels {
        let radio = self.radio.as_mut().is_some_and(|radio| radio.line(now));
        let [ledc, rmt, pcnt] = self.outputs.lines();
        Levels {
            timers: self.timers.each_ref().map(Group::lines),
            gpio: self.pins.lines(),
            uarts: self.uarts.each_ref().map(Uart::interrupts),
            ledc,
            rtc: self.rtc.line(),
            rmt,
            pcnt,
            others: self.buses.lines
                | u128::from(radio)
                | u128::from(self.rsa.line(now)) << rsa::SOURCE,
        }
    }

    /// The first core cycle at which an interrupt line may move by itself.
    fn next_event(&mut self, cycle: Cycle) -> Option<Cycle> {
        let now = self.tick(cycle);
        let radio = self.radio.as_mut().and_then(|radio| radio.next_event(now));
        let timers = self.timers.iter().filter_map(Group::next_event);
        let parts = self.uart_next.min(self.outputs.next).min(self.buses.next);
        let parts = Some(parts).filter(|&at| at < NEVER);
        let first = timers
            .chain(self.rtc.next_event())
            .chain(parts)
            .chain(radio)
            .chain(self.rsa.next_event())
            .min()?;
        Some(self.clock.cycle_after(first))
    }

    fn stop(&mut self, why: impl Into<Why>) -> Exit {
        self.fault = Some(why.into());
        Exit::Stop
    }

    /// An access where nothing answers.
    fn absent(&mut self, addr: u32, cause: Cause) -> Exit {
        match addr >> 29 {
            _ if flash::PSRAM.contains(&addr) => self.stop(flash::NO_PSRAM),
            1..=3 => self.stop(Why::NoAnswer(addr)),
            _ => Exit::Fault(cause),
        }
    }

    /// The place in memory `addr` names for `core`. Only the PRO CPU is on the bus of RTC fast
    /// memory.
    fn place(&mut self, core: CoreId, addr: u32) -> Result<Option<Place>, Exit> {
        let place = memory::place(addr);
        if core == CoreId::App && matches!(place, Some(Place::RtcFast(_))) {
            let what = "a use of RTC fast memory";
            return Err(self.stop(Refused::Setting("the APP CPU", what)));
        }
        Ok(place)
    }

    /// The word at `addr` in a flash window, as `core` reads it.
    fn flash_word(&mut self, core: CoreId, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        if !self.dport.reads_flash(core, addr) {
            return Err(self.stop(Why::CacheOff(addr)));
        }
        let now = self.tick(cycle);
        let deaf = self.flash.is_deaf(now);
        if self.flash.is_busy(now) && !deaf {
            return Err(self.stop(FlashRefusal::Busy(None)));
        }
        match self.flash.word(core, addr) {
            Some(_) if deaf => Ok(u32::MAX),
            Some(word) => Ok(word),
            None => Err(self.stop(Why::Unmapped(addr))),
        }
    }

    fn fetch(&mut self, core: CoreId, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        if let Some(place) = self.place(core, addr)?
            && let Some(word) = self.memory.fetch(place)
        {
            return Ok(word);
        }
        if memory::ROM.contains(&addr) {
            return Ok(self.memory.rom_code(addr).expect("a ROM word"));
        }
        if flash::CODE.contains(&addr) {
            return self.flash_word(core, cycle, addr);
        }
        Err(self.absent(addr, Cause::InstFetchProhibited))
    }

    fn load(&mut self, core: CoreId, cycle: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        if let Some(place) = self.place(core, addr)? {
            return Ok(self.memory.read(place, width));
        }
        if let Some(value) = self.memory.rom(core, addr, width) {
            return Ok(value);
        }
        if flash::DATA.contains(&addr) || flash::CODE.contains(&addr) {
            let word = self.flash_word(core, cycle, addr & !3)?;
            return Ok(part(word, addr, width));
        }
        let Some(register) = blocks::register(addr) else {
            return Err(self.absent(addr, Cause::LoadProhibited));
        };
        let now = self.stamp(cycle);
        match self.read_register(now, register & !3) {
            Ok(word) => Ok(part(word, register, width)),
            Err(refused) => Err(self.stop(refused)),
        }
    }

    fn store(
        &mut self,
        step: &Step,
        cycle: Cycle,
        addr: u32,
        width: Width,
        value: u32,
    ) -> Result<(), Exit> {
        if let Some(place) = self.place(step.core, addr)? {
            self.memory.write(place, width, value);
            return Ok(());
        }
        // The cache only reads, so IDF's fatal-errors guide lists a store here under this cause.
        if flash::DATA.contains(&addr) || flash::CODE.contains(&addr) {
            return Err(if self.dport.reads_flash(step.core, addr) {
                Exit::Fault(Cause::LoadStoreError)
            } else {
                self.stop(Why::CacheOff(addr))
            });
        }
        let Some(register) = blocks::register(addr) else {
            return Err(self.absent(addr, Cause::StoreProhibited));
        };
        if width != Width::Word {
            let refused = Refused::Setting("a register", "a store of less than a word");
            return Err(self.stop(refused));
        }
        // The other core's late access can have stamped a tick past this store's cycle, and the next
        // store's too. They still land a cycle apart, or a pulse between them would have no length.
        let now = self.stamp(cycle).max(self.apart[step.core as usize]);
        self.latest = now;
        let guards = has_watchdog(register);
        let before = guards.then(|| self.resets_at()).flatten();
        let mut stored = self.write_register(step, now, register, value);
        if self.changes.iter().any(|change| change.at == now) {
            self.apart[step.core as usize] = Tick(now.0 + self.clock.source.cpu());
        }
        if CLOCKS.contains(&register) {
            stored = stored.and_then(|()| self.reclock(cycle, now));
        }
        if let Err(why) = stored {
            return Err(self.stop(why));
        }
        // The run goes to the next watchdog reset, so it returns to look for an earlier one.
        if guards && let Some((at, _)) = self.resets_at() {
            self.asks |= before.is_none_or(|(was, _)| at < was);
        }
        self.steer |= step.other_sleeps && !quiet(register);
        Ok(())
    }

    /// The register at `addr`, a multiple of 4. Out of line, so a load from memory stays short.
    #[inline(never)]
    fn read_register(&mut self, now: Tick, addr: u32) -> Result<u32, Refused> {
        let offset = addr & 0xfff;
        self.run_parts(now);
        match addr & !0xfff {
            _ if flash::TABLES.contains(&addr) => Some(self.flash.read_map(addr)),
            dport::BASE => (self.dport.read(offset)).or_else(|| {
                self.timers.iter_mut().for_each(|group| group.settle(now));
                self.rtc.settle(now);
                let levels = self.levels(now);
                self.matrix.read(offset, &levels)
            }),
            pins::GPIO => {
                self.outputs.catch_up(&mut self.pins, now);
                match offset {
                    pins::STRAP => Some(self.pins.latch_straps()?),
                    pins::IN | pins::IN1 => {
                        let [buses, sends] = [
                            self.buses.hidden(&self.pins, now),
                            self.outputs.hidden(&self.pins),
                        ];
                        let hidden = [buses[0] | sends[0], buses[1] | sends[1]];
                        Some(self.pins.inputs(hidden)[usize::from(offset == pins::IN1)])
                    }
                    _ => self.pins.read(offset),
                }
            }
            pins::IO_MUX => self.pins.read_mux(offset),
            _ if pins::RTC_IO.contains(&addr) => self.pins.read_rtc(offset - 0x400),
            block if uart::BASES.contains(&block) => {
                let index = self.uart(block)?;
                let word = self.uarts[index].read(offset);
                self.route(now);
                word
            }
            block if let Some(clock) = outputs::clock(block) => {
                self.runs(block, clock)?;
                self.outputs.read(now, block, offset).transpose()?
            }
            block if let Some(clock) = buses::clock(block) => {
                // LovyanGFX and M5GFX wait for `SPI_USR` to clear before they give the controller
                // its clock. No manual says what a board reads there. They go on, so the bit
                // reads clear, as in a controller that sends nothing.
                if !(super::spi::BASES.contains(&block) && offset == super::spi::CMD) {
                    self.bus(block, clock, offset)?;
                }
                self.buses.read(block, offset)
            }
            sha::BASE if self.dport.crypto_runs(dport::SHA) => self.sha.read(offset),
            sha::BASE => return Err(SHA_OFF),
            aes::BASE if self.dport.crypto_runs(dport::AES) => self.aes.read(offset),
            aes::BASE => return Err(AES_OFF),
            rsa::BASE if self.dport.crypto_runs(dport::RSA) => self.rsa.read(now, offset),
            rsa::BASE => return Err(RSA_OFF),
            flash::SPI1 => self.flash.read_spi1(offset),
            flash::SPI0 => self.flash.read_spi0(offset),
            rtc::BASE if offset < 0x400 => self.rtc.read(now, offset),
            rtc::BASE if addr >= adc::BASE => self.adc.read(now, addr - adc::BASE),
            analog::BASE => self.analog.read(offset),
            efuse::BASE => self.efuse.read(now, offset),
            _ if addr == efuse::SYSCON_DATE => Some(self.efuse.syscon_date()),
            _ if addr == WDEV_RND => {
                let clocks = self.kept.read(kept::WIFI_CLK_EN).expect("a kept register");
                if clocks & RNG_EN == 0 {
                    return Err(Refused::Setting("the random number generator", OFF));
                }
                Some(self.rng.read(now))
            }
            block if timers::BASES.contains(&block) => {
                let group = self.group(block)?;
                self.timers[group].read(now, offset)
            }
            _ => None,
        }
        .or_else(|| wifi::read(self.radio.as_deref_mut()?, now, addr))
        .or_else(|| self.sensors.as_ref()?.load(addr))
        .or_else(|| self.kept.read(addr))
        .ok_or_else(|| blocks::unkept(addr))
    }

    /// A store to the register at `addr`, a multiple of 4. Out of line, as a load of one is.
    #[inline(never)]
    fn write_register(
        &mut self,
        _step: &Step,
        now: Tick,
        addr: u32,
        value: u32,
    ) -> Result<(), Why> {
        let offset = addr & 0xfff;
        let refused = |refused| Err(Why::Refused(refused));
        self.run_parts(now);
        match addr & !0xfff {
            _ if flash::TABLES.contains(&addr) => {
                self.flash.write_map(addr, value);
                self.memory.code.moved();
                Some(Ok(()))
            }
            dport::BASE => (self.write_dport(now, offset, value))
                .or_else(|| told(self.matrix.write(offset, value))),
            pins::GPIO if offset < pins::SETTINGS && !self.pins.turns(offset, value) => {
                let stored = self.pins.write(offset, value, self.flash.lines());
                self.pins.watched(now);
                self.route(now);
                told(stored)
            }
            // A store that may give a pad to another signal, or something to watch it.
            pins::GPIO | pins::IO_MUX => {
                self.outputs.show_all(&mut self.pins, now);
                let stored = if addr & !0xfff == pins::GPIO {
                    self.pins.write(offset, value, self.flash.lines())
                } else {
                    self.pins.write_mux(offset, value, self.flash.lines())
                };
                self.pins.watched(now);
                self.watch(now);
                told(stored)
            }
            _ if pins::RTC_IO.contains(&addr) => {
                let turns = self.pins.turns_rtc(offset - 0x400, value);
                if turns {
                    self.outputs.show_all(&mut self.pins, now);
                }
                let stored = self.pins.write_rtc(offset - 0x400, value);
                if turns {
                    self.watch(now);
                } else {
                    self.route(now);
                }
                told(stored)
            }
            // After each restart the ROM clears UART1's interrupts with its clock off.
            block if addr == uart::BASES[1] + uart::INT_CLR && self.uart(block).is_err() => {
                Some(Ok(()))
            }
            block if uart::BASES.contains(&block) => {
                let index = self.uart(block)?;
                let stored = self.uarts[index].write(now, offset, value);
                self.route(now);
                // A new baud rate may bring the next edge nearer.
                self.recall();
                told(stored)
            }
            block if let Some(clock) = outputs::clock(block) => {
                self.runs(block, clock)?;
                let pll = matches!(self.clock.source, Source::Pll(_));
                let heard = self.outputs.inputs();
                let stored = (self.outputs).write(now, block, offset, value, pll, &self.pins);
                if heard == self.outputs.inputs() {
                    self.follow(now);
                    self.route(now);
                } else {
                    self.watch(now);
                }
                told(stored)
            }
            block if let Some(clock) = buses::clock(block) => {
                self.bus(block, clock, offset)?;
                let mut reach = Reach {
                    pins: &mut self.pins,
                    memory: &self.memory,
                    dma: [0, 1].map(|index| self.dport.feeds_spi(index)),
                };
                let stored = self.buses.write(now, block, offset, value, &mut reach);
                self.recall();
                self.route(now);
                told(stored)
            }
            sha::BASE if self.dport.crypto_runs(dport::SHA) => {
                self.sha.write(offset, value).map(Ok)
            }
            sha::BASE => return refused(SHA_OFF),
            aes::BASE if self.dport.crypto_runs(dport::AES) => told(self.aes.write(offset, value)),
            aes::BASE => return refused(AES_OFF),
            rsa::BASE if self.dport.crypto_runs(dport::RSA) => {
                told(self.rsa.write(now, self.clock.source.apb(), offset, value))
            }
            rsa::BASE => return refused(RSA_OFF),
            flash::SPI1 => self.write_spi1(now, offset, value),
            flash::SPI0 if offset == flash::EXT3 && value == flash::PSRAM_EXT3 => {
                return refused(flash::PSRAM_START);
            }
            flash::SPI0 => self
                .flash
                .write_spi0(offset, value)
                .map(|ran| ran.map_err(Why::Flash)),
            rtc::BASE if offset < 0x400 => self.write_rtc(now, offset, value),
            rtc::BASE if addr >= adc::BASE => {
                let (hz, divider) = self.rtc.fast_clock();
                let around = adc::Around {
                    cycle: adc::cycle(hz, divider),
                    syscon: self.kept.read(adc::SARADC_CTRL).expect("a kept register"),
                    nets: self.pads,
                };
                let stored = self.adc.write(now, addr - adc::BASE, value, &around);
                self.asks |= self.adc.waits().is_some();
                told(stored)
            }
            analog::BASE => told(self.analog.write(offset, value)),
            efuse::BASE => told(self.efuse.write(now, offset, value)),
            block if timers::BASES.contains(&block) => {
                let group = self.group(block)?;
                told(self.timers[group].write(now, offset, value))
            }
            _ => None,
        }
        .or_else(|| self.write_radio(now, addr, value))
        .or_else(|| told(self.sensors.as_mut()?.store(addr, value)))
        .or_else(|| {
            let crashed = panicked(self.recorded());
            let stored = self.kept.write(addr, value);
            // IDF's start takes the record of a crash away once it has read it.
            self.starts += u32::from(crashed && !panicked(self.recorded()));
            self.follow_kept(now, addr, value);
            told(stored).map(|stored| stored.and_then(|()| self.follow_power(now, addr, value)))
        })
        .unwrap_or_else(|| refused(blocks::unkept(addr)))
    }

    /// What a store can change of what the radio draws: its channel, and whether it has a frame.
    fn on_radio(&self) -> (Option<u8>, bool) {
        let radio = self.radio();
        let frame = radio.and_then(Radio::end).is_some();
        (radio.and_then(Radio::tuned), frame)
    }

    /// Has the run look at what the chip draws where a store changed [`Soc::on_radio`].
    fn retuned(&mut self, now: Tick, before: (Option<u8>, bool)) {
        if self.draws && self.on_radio() != before {
            self.redraw(now);
            self.asks = true;
        }
    }

    /// A store to a word the radio keeps.
    fn write_radio(&mut self, now: Tick, addr: u32, value: u32) -> Option<Result<(), Why>> {
        let before = self.on_radio();
        let radio = self.radio.as_deref_mut()?;
        if self.adc.on_test_input() && wifi::measures(radio, addr, value) {
            let sensors = self.sensors.as_mut().expect("a chip with its radio");
            if !sensors.reads_supply(radio.rf_on()) {
                return Some(Err(adc::TEST.into()));
            }
        }
        let byte = sram_byte(&self.memory);
        match wifi::write(radio, now, addr, value, byte) {
            Store::Unkept => return None,
            Store::Kept => {}
            // The frame's end is a halt of the run.
            Store::Sent => self.asks = true,
            Store::Refused(setting) => {
                return Some(Err(Refused::Setting(wifi::PART, setting).into()));
            }
        }
        self.retuned(now, before);
        Some(Ok(()))
    }

    /// Has the pads follow a store to a kept word that holds them, and the RTC check its memory.
    fn follow_kept(&mut self, now: Tick, addr: u32, value: u32) {
        match addr {
            kept::DIG_ISO | kept::HOLD_FORCE => {
                let kept = |register| self.kept.read(register).expect("a kept register");
                self.outputs.show_all(&mut self.pins, now);
                self.pins.hold(Holds {
                    force: kept(kept::HOLD_FORCE),
                    digital_off: kept(kept::DIG_ISO) & kept::FORCE_UNHOLD != 0,
                });
                self.watch(now);
            }
            // `RTC_MEM_CRC_START`, with `RTC_MEM_CRC_ADDR` and `RTC_MEM_CRC_LEN` in words, the
            // latter less one. The model has the check done at once.
            kept::RTC_MEM_CONF if value & 1 << 8 != 0 => {
                let (at, len) = (value >> 9 & 0x7ff, (value >> 20 & 0x7ff) + 1);
                let crc = self.memory.rtc_fast_crc(4 * at, 4 * len);
                self.kept.put(kept::RTC_MEM_CRC_RES, crc);
                self.kept.put(kept::RTC_MEM_CONF, value | 1 << 31);
            }
            kept::RTC_MEM_CONF => self.kept.put(kept::RTC_MEM_CONF, value & !(1 << 31)),
            _ => {}
        }
    }

    /// Has the radio follow a store to a kept word that feeds it or resets its MAC.
    fn follow_power(&mut self, now: Tick, addr: u32, value: u32) -> Result<(), Why> {
        let before = self.on_radio();
        let Some(radio) = self.radio.as_deref_mut() else {
            return Ok(());
        };
        let refused = |setting| Err(Refused::Setting(wifi::PART, setting).into());
        match addr {
            wifi::ANA_CONF => {
                if let Some(setting) = radio.power(now, value) {
                    return refused(setting);
                }
            }
            wifi::DIG_PWC | wifi::DIG_ISO => {
                let kept = |register| self.kept.read(register).expect("a kept register");
                radio.set_domain(now, kept(wifi::DIG_PWC), kept(wifi::DIG_ISO));
            }
            wifi::CORE_RST_EN if value & wifi::MAC_RST != 0 => radio.reset_mac(now),
            _ => {}
        }
        self.retuned(now, before);
        Ok(())
    }

    fn write_spi1(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        Some(match self.flash.write_spi1(now, offset, value)? {
            Ok(changed) => {
                if changed {
                    self.memory.code.moved();
                }
                Ok(())
            }
            Err(refusal) => Err(refusal.into()),
        })
    }

    /// Refuses the part at `base` unless `DPORT_PERIP_CLK_EN_REG`'s `bit` gives it its clock and
    /// it is out of reset.
    fn runs(&self, base: u32, bit: u32) -> Result<(), Refused> {
        if self.dport.runs(bit) {
            Ok(())
        } else {
            Err(Refused::Setting(blocks::part(base), OFF))
        }
    }

    /// Checks a use of `offset` in the bus controller at `base`.
    fn bus(&self, base: u32, bit: u32, offset: u32) -> Result<(), Refused> {
        if i2c::BASES.contains(&base) && offset == i2c::SLAVE_ADDR && !self.dport.runs(bit) {
            return Err(Refused::Setting(blocks::part(base), i2c::SLAVE));
        }
        self.runs(base, bit)
    }

    /// The timer group at `base`, while it runs.
    fn group(&self, base: u32) -> Result<usize, Refused> {
        let group = usize::from(base == timers::BASES[1]);
        self.runs(base, TIMER_GROUPS[group]).map(|()| group)
    }

    /// The UART at `base`, while it runs.
    fn uart(&self, base: u32) -> Result<usize, Refused> {
        let index = uart::BASES.iter().position(|&at| at == base);
        let index = index.expect("a UART's base");
        self.runs(base, UARTS[index]).map(|()| index)
    }

    /// Resets the peripherals whose reset bit is set, and refuses to stop a timer that counts.
    fn follow_resets(&mut self, now: Tick) -> Result<(), Refused> {
        for (index, bit) in TIMER_GROUPS.into_iter().enumerate() {
            if self.dport.in_reset() & 1 << bit != 0 {
                self.timers[index] = Group::new(index, now, self.clock.source.apb());
                self.timers[index].hold(now);
            } else if !self.dport.runs(bit) && self.timers[index].counts() {
                let what = "a timer that counts with the group's clock off";
                return Err(Refused::Setting(blocks::part(timers::BASES[index]), what));
            }
        }
        for (index, bit) in UARTS.into_iter().enumerate() {
            if self.dport.in_reset() & 1 << bit != 0 {
                self.uarts[index].reset();
                self.route(now);
            }
        }
        for (bit, base) in outputs::CLOCKS {
            if self.dport.in_reset() & 1 << bit != 0 {
                self.outputs.reset(base, self.part_clocks());
                self.follow(now);
                self.route(now);
            } else if !self.dport.runs(bit) {
                if self.outputs.counts(base) {
                    let what = "its clock turned off while it counts, sends or receives";
                    return Err(Refused::Setting(blocks::part(base), what));
                }
                self.outputs.rest(base);
            }
        }
        if self.dport.in_reset() & 1 << dport::SPI_DMA != 0 {
            self.buses.reset_dma();
        }
        for (bit, base) in buses::CLOCKS {
            if self.dport.in_reset() & 1 << bit != 0 {
                self.buses.reset(now, base);
                self.buses.show(&mut self.pins);
                self.route(now);
            } else if !self.dport.runs(bit) && self.buses.runs(base) {
                let what = "its clock turned off in the middle of a transfer";
                return Err(Refused::Setting(blocks::part(base), what));
            }
        }
        Ok(())
    }

    fn write_dport(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        let steer = self.dport.write(offset, value)?;
        if let Err(refused) = self.follow_resets(now) {
            return Some(Err(refused.into()));
        }
        if self.dport.crypto_reset(dport::AES) {
            self.aes = Aes::default();
        }
        if self.dport.crypto_reset(dport::SHA) {
            self.sha = Sha::default();
        }
        let runs = self.dport.crypto_runs(dport::RSA);
        self.rsa.power(now, self.clock.source.apb(), runs);
        Some(steer.map_err(Why::Refused).map(|steer| {
            self.steer |= steer.hold || steer.reset;
            if steer.reset {
                self.core_resets[CoreId::App as usize] = true;
                self.rtc.note_reset(CoreId::App, ResetCause::AppCpu);
            }
        }))
    }

    /// Has the run put the chip to sleep, unless the RTC controller rejects that.
    fn ask_for_sleep(&mut self, now: Tick) -> Result<(), Refused> {
        let refused = |what| Err(Refused::Setting("the RTC controller", what));
        let deep = self.kept.read(kept::DIG_PWC).expect("a kept register") >> 31 != 0;
        let sources = self.rtc.wake_sources()?;
        if deep && sources & sleep::GPIO != 0 {
            return refused("a wake from a deep sleep by GPIO");
        }
        if sources & sleep::EXT0 != 0 && !self.rtc_pins_powered() {
            return refused("a wake by ext0 with the power of the RTC pins off");
        }
        if self.rtc.rejects(now, deep, &self.pins)? {
            return Ok(());
        }
        if !deep {
            self.may_doze()?;
        }
        self.sleep_asked = Some(deep);
        self.asks = true;
        Ok(())
    }

    /// Whether the RTC's side of the pads keeps its power in a sleep: `RTC_CNTL_PD_EN` lets it go,
    /// and `RTC_CNTL_FORCE_PU` keeps it on whatever that says.
    fn rtc_pins_powered(&self) -> bool {
        self.powered_asleep(1 << 20, 1 << 19)
    }

    /// The same of RTC slow memory, by `RTC_CNTL_SLOWMEM_PD_EN` and its `FORCE_PU`.
    fn slow_memory_powered(&self) -> bool {
        self.powered_asleep(1 << 17, 1 << 16)
    }

    /// Why the run stopped in the ROM at `pc`, after an exception at `raised_at`, where the ROM
    /// called a wake stub in RTC slow memory that had no power in the deep sleep. IDF keeps its
    /// stub there (IDF v5.5.5, `components/esp_hw_support/sleep_modes.c`,
    /// `esp_default_wake_deep_sleep`), and the ROM's vectors take the exception to a debugger.
    pub(crate) fn lost_wake_stub(&self, pc: u32, raised_at: u32) -> Option<Refused> {
        let what = "the wake stub, which it lost in the deep sleep because esp_sleep_pd_config() \
                    turned ESP_PD_DOMAIN_RTC_SLOW_MEM off, so leave that domain on,";
        let lost = self.rtc.cause(CoreId::Pro) == ResetCause::DeepSleep
            && !self.slow_memory_powered()
            && memory::ROM.contains(&pc)
            && memory::RTC_SLOW.contains(&raised_at);
        lost.then_some(Refused::Setting("RTC slow memory", what))
    }

    fn powered_asleep(&self, off: u32, on: u32) -> bool {
        let pwc = self.kept.read(kept::PWC).expect("a kept register");
        pwc & off == 0 || pwc & on != 0
    }

    /// Refuses a light sleep in the middle of something that its clock would stop.
    fn may_doze(&self) -> Result<(), Refused> {
        let what = "a light sleep while it runs";
        let outputs = outputs::CLOCKS.into_iter();
        let outputs = outputs.filter(|&(bit, base)| {
            let counts = base != pcnt::BASE && self.outputs.counts(base);
            self.dport.runs(bit) && counts
        });
        let buses = buses::CLOCKS.into_iter();
        let buses = buses.filter(|&(_, base)| self.buses.runs(base));
        let uarts = uart::BASES.into_iter().zip(&self.uarts);
        let uarts = uarts.filter(|(_, uart)| uart.sends()).map(|(base, _)| base);
        let bases = outputs.chain(buses).map(|(_, base)| base).chain(uarts);
        let radio = self
            .radio()
            .is_some_and(Radio::tx_busy)
            .then_some(wifi::PART);
        match bases.map(blocks::part).chain(radio).next() {
            Some(part) => Err(Refused::Setting(part, what)),
            None => Ok(()),
        }
    }

    /// Falls asleep where the cores stand, at cycle `at`. A deep sleep takes the power of the
    /// digital core, so all in it starts over, and the memories without power lose what they hold.
    pub(crate) fn fall_asleep(&mut self, deep: bool, at: Cycle) -> Sleeping {
        self.settle(at);
        let now = self.stamp(at);
        let sources = self.rtc.wake_sources().expect("a sleep that was asked for");
        let ext1 = if sources & sleep::EXT1 != 0 {
            self.rtc.ext1_pads()
        } else {
            0
        };
        self.pins
            .watched_asleep(now, sources & sleep::EXT0 != 0, ext1);
        self.redraw(now);
        let asleep = self.rtc.sleep(now, deep);
        if deep {
            let iso = self.kept.read(kept::DIG_ISO).expect("a kept register");
            let auto_hold = iso & kept::AUTOHOLD_EN != 0;
            self.cut(now);
            self.pins.sleep(auto_hold, self.rtc_pins_powered());
            // `RTC_CNTL_FASTMEM_PD_EN` and its `FORCE_PU`.
            let fast = !self.powered_asleep(1 << 14, 1 << 13);
            let slow = !self.slow_memory_powered();
            self.reset(ResetCause::DeepSleep, at);
            self.memory.clear_after_sleep(true, fast, slow);
        }
        if let Some(radio) = &mut self.radio {
            radio.set_sleeping(now, true);
        }
        asleep
    }

    /// The wake sources up at `now`, in a sleep. The pads that `ext1` finds stay in its status.
    pub(crate) fn wakes(&mut self, now: Tick) -> u32 {
        let up = self.rtc.up(now, &self.pins);
        if up & sleep::EXT1 != 0 {
            self.rtc.note_ext1(&self.pins);
        }
        up
    }

    /// Sets the level of `pad`'s net in a sleep, and returns the wake sources then up.
    pub(crate) fn input_asleep(&mut self, now: Tick, pad: u8, level: bool) -> u32 {
        self.pins.set_net_asleep(pad, level);
        self.wakes(now)
    }

    /// Wakes at `to` for `sources` where the cores stand, at cycle `at`. After a light sleep each
    /// part of the digital core goes on where its clock stood. After a deep one a reset follows.
    pub(crate) fn wake(&mut self, asleep: &Sleeping, to: Tick, sources: u32, at: Cycle) {
        let from = asleep.entered;
        self.clock.advance_paused(to.0 - self.time(at).0);
        self.latest = to;
        self.parts = to;
        self.rtc.wake(from, to, sources);
        if asleep.deep {
            self.pins.wake();
            return;
        }
        let delta = to.0 - from.0;
        for group in &mut self.timers {
            group.pause(from, to);
        }
        for uart in &mut self.uarts {
            uart.pause(delta);
        }
        self.rng.shift(from, to);
        if let Some(radio) = &mut self.radio {
            radio.set_sleeping(to, false);
        }
        self.redraw(to);
        self.route(to);
    }

    fn write_rtc(&mut self, now: Tick, offset: u32, value: u32) -> Option<Result<(), Why>> {
        let steer = self.rtc.write(now, offset, value)?;
        if matches!(steer, Ok(steer) if steer.sleep) {
            return Some(self.ask_for_sleep(now).map_err(Why::Refused));
        }
        Some(steer.map_err(Why::Refused).map(|steer| {
            self.steer |= steer.hold;
            for id in [CoreId::Pro, CoreId::App] {
                if steer.cpu[id as usize] {
                    self.steer = true;
                    self.core_resets[id as usize] = true;
                    self.rtc.note_reset(id, ResetCause::SoftwareCpu);
                    if id == CoreId::Pro {
                        self.flash.restart(now);
                        if let Some(sensors) = &mut self.sensors {
                            sensors.restart();
                        }
                    }
                }
            }
            if steer.system {
                self.chip_reset = Some(ResetCause::Software);
                self.asks = true;
            }
        }))
    }
}

/// The clock at every reset, the crystal's.
const RESET_CLOCK: Source = Source::Xtal(1);

/// The registers the clocks depend on: `DPORT_CPU_PER_CONF_REG`, `RTC_CNTL_OPTIONS0_REG`,
/// `RTC_CNTL_CLK_CONF_REG`, the analog bus's command, `SYSCON_SYSCLK_CONF_REG` and the two dividers of
/// `REF_TICK`.
const CLOCKS: [u32; 7] = [
    dport::BASE + 0x3c,
    rtc::BASE,
    rtc::BASE + 0x70,
    analog::BASE + 0x10,
    kept::SYSCLK_CONF,
    kept::XTAL_TICK_CONF,
    kept::PLL_TICK_CONF,
];

/// `WDEV_RND_REG`, the random number generator's word. IDF v5.5.5,
/// `components/soc/esp32/include/soc/wdev_reg.h`.
const WDEV_RND: u32 = 0x3ff7_5144;

/// The UARTs' clocks at every reset, with `SYSCON_XTAL_TICK_CONF_REG`'s reset value.
const RESET_CLOCKS: Clocks = Clocks {
    apb: XTAL,
    ref_tick: 40 * XTAL,
};

/// Each UART's bit in `DPORT_PERIP_CLK_EN_REG`.
const UARTS: [u32; 3] = [2, 5, 23];

/// Each timer group's bit in `DPORT_PERIP_CLK_EN_REG`.
const TIMER_GROUPS: [u32; 2] = [13, 15];

const OFF: &str = "a use with its clock off or in reset";
const SHA_OFF: Refused = Refused::Setting("the SHA accelerator", OFF);
const AES_OFF: Refused = Refused::Setting(aes::PART, OFF);
const RSA_OFF: Refused = Refused::Setting(rsa::PART, OFF);

/// Where the data bus address `at` lies in SRAM, which the MAC's DMA reaches.
fn sram(at: u32) -> Option<Place> {
    memory::place(at).filter(|place| matches!(place, Place::Sram(_)))
}

fn sram_byte(memory: &Memory) -> impl Fn(u32) -> Option<u8> + '_ {
    |at| sram(at).map(|place| memory.read(place, Width::Byte) as u8)
}

fn told(kept: Option<Result<(), Refused>>) -> Option<Result<(), Why>> {
    kept.map(|kept| kept.map_err(Why::Refused))
}

/// Whether a store to this register moves no interrupt line, starts nothing and changes nothing
/// the other core reads, so it wakes no parked core.
fn quiet(register: u32) -> bool {
    match register & !0xfff {
        aes::BASE | sha::BASE => true,
        rsa::BASE => rsa::in_memory(register & 0xfff),
        block if timers::BASES.contains(&block) => timers::quiet(register & 0xfff),
        _ => false,
    }
}

/// Whether a store to this register may bring a watchdog's reset nearer.
fn has_watchdog(register: u32) -> bool {
    let block = register & !0xfff;
    matches!(block, rtc::BASE | dport::BASE) || timers::BASES.contains(&block)
}

/// Every field, by how two cores that run ahead of each other learn of what it does to RAM or to
/// an interrupt line. A new field does not compile until it has a place here, which
/// `docs/engine/README.md#two-busy-cores` helps to choose.
const _: fn(Soc) = |soc| {
    let Soc {
        // Acts at a cycle `next_event` gives, which ends a stretch. DMA writes RAM there too.
        timers: _,
        rtc: _,
        uarts: _,
        uart_next: _,
        outputs: _,
        buses: _,
        parts: _,
        rsa: _,
        radio: _,
        // Changes only at an access to a register, which no stretch runs, or between two runs.
        clock: _,
        dport: _,
        aes: _,
        sha: _,
        kept: _,
        efuse: _,
        rng: _,
        adc: _,
        analog: _,
        sensors: _,
        pins: _,
        matrix: _,
        pads: _,
        clock_since: _,
        // The memory. `plain_store`, `constant` and `code` say what a stretch may do there, and none
        // starts while the flash is busy.
        memory: _,
        flash: _,
        // What an access leaves for the end of its slice. A stretch starts with no steer and no ask.
        shown: _,
        changes: _,
        hears: _,
        ended: _,
        promised: _,
        draws: _,
        redrawn: _,
        starts: _,
        latest: _,
        apart: _,
        steer: _,
        core_resets: _,
        chip_reset: _,
        sleep_asked: _,
        asks: _,
        fault: _,
    } = soc;
};

impl Chip for Soc {
    const RAM: usize = memory::SRAM_LEN;

    #[inline]
    fn ram_offset(addr: u32, _: Width) -> Result<Option<u32>, Exit> {
        Ok(match memory::place(addr) {
            Some(Place::Sram(at)) => Some(at),
            _ => None,
        })
    }

    fn ram(&self) -> &PagedRam {
        self.memory.sram()
    }

    fn ram_mut(&mut self) -> &mut PagedRam {
        self.memory.sram_mut()
    }

    #[inline]
    fn plain_store(&self, at: u32, _: Width) -> bool {
        !self.memory.fetches(at)
    }

    /// The mask ROM and the flash. No stretch starts while the flash is busy, and only a store to
    /// a register makes it so or changes what a core reads there.
    fn constant(&self, core: CoreId, addr: u32, width: Width) -> Option<u32> {
        if let Some(value) = self.memory.rom(core, addr, width) {
            return Some(value);
        }
        let flash = flash::DATA.contains(&addr) || flash::CODE.contains(&addr);
        if !flash || !self.dport.reads_flash(core, addr) {
            return None;
        }
        Some(part(self.flash.word(core, addr & !3)?, addr, width))
    }

    fn code(&self, core: CoreId, addr: u32) -> Option<u32> {
        if let Some(place @ Place::Sram(at)) = memory::place(addr) {
            return (self.memory.fetches(at)).then(|| self.memory.read(place, Width::Word));
        }
        if memory::ROM.contains(&addr) {
            return self.memory.rom_code(addr);
        }
        if flash::CODE.contains(&addr) {
            return self.constant(core, addr, Width::Word);
        }
        None
    }

    fn code_version(&self) -> u64 {
        self.memory.code.version()
    }

    fn on_instruction_bus(addr: u32) -> bool {
        memory::on_instruction_bus(addr)
    }

    /// The stretch ends where a line can move, which is also where a peripheral next steps.
    fn stretch(&mut self, start: Cycle, until: Cycle) -> Option<Stretch> {
        let now = self.tick(start);
        if self.steer || self.asks || self.flash.is_busy(now) || self.flash.is_deaf(now) {
            return None;
        }
        let lines = self.lines(start);
        let next = self.next_event(start);
        let limit = until.min(next.unwrap_or(until));
        (!self.steer && !self.asks).then_some(Stretch { limit, lines, next })
    }

    fn lines(&mut self, at: Cycle) -> [u32; 2] {
        self.settle(at);
        let levels = self.levels(self.tick(at));
        [0, 1].map(|core| self.matrix.lines(core, &levels))
    }

    /// Only an access to a register stamps a tick here.
    fn ran(&mut self, _: Cycle, _: Option<Cycle>) {}

    fn strict_load(&mut self, core: CoreId, now: Cycle, addr: u32, width: Width) -> Option<u32> {
        self.load(core, now, addr, width).ok()
    }

    fn strict_fetch(&mut self, core: CoreId, now: Cycle, addr: u32) -> Option<u32> {
        self.fetch(core, now, addr).ok()
    }
}

/// What one core sees of the chip.
pub(crate) struct CoreBus<'a> {
    soc: &'a mut Soc,
    step: Step,
}

impl<'a> CoreBus<'a> {
    pub(crate) fn new(soc: &'a mut Soc, step: Step) -> Self {
        CoreBus { soc, step }
    }

    /// The start of the slice's last step.
    pub(crate) fn start(&self) -> Cycle {
        self.step.start
    }

    /// Wakes a parked core when an access at `now` reaches its wake. A step's refetch can put its
    /// access a cycle past its start, and what the access settles there shows at once in a poll
    /// that comes later in the order, even one at a cycle before the wake.
    #[inline]
    fn wake_other(&mut self, now: Cycle) {
        self.soc.steer |= now >= self.step.other_wakes;
    }

    fn watches(&self, addr: u32) -> bool {
        let watched = self.step.watched.and_then(memory::place);
        watched.is_some() && memory::place(addr & !3) == watched
    }
}

impl Bus for CoreBus<'_> {
    fn instruction_bus(&self, addr: u32) -> bool {
        memory::on_instruction_bus(addr)
    }

    fn fetch(&mut self, now: Cycle, addr: u32) -> Result<u32, Exit> {
        self.soc.fetch(self.step.core, now, addr)
    }

    fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        self.wake_other(now);
        self.soc.load(self.step.core, now, addr, width)
    }

    /// A store to the word the other core spins on, or one that moves the code version, wakes
    /// that core, which would read the word or fetch its next op after this step.
    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        self.wake_other(now);
        if self.step.watched.is_none() {
            return self.soc.store(&self.step, now, addr, width, value);
        }
        let version = self.soc.memory.code.version();
        let stored = self.soc.store(&self.step, now, addr, width, value);
        if self.watches(addr) || self.soc.memory.code.version() != version {
            self.soc.steer = true;
        }
        stored
    }

    fn interrupts(&mut self, now: Cycle) -> u32 {
        self.step.start = now;
        self.soc.settle(now);
        let at = self.soc.tick(now);
        let levels = self.soc.levels(at);
        self.soc.matrix.lines(self.step.core as usize, &levels)
    }

    fn begin_step(&mut self, now: Cycle) {
        self.step.start = now;
    }

    fn access_moves_lines(&self, addr: u32) -> bool {
        blocks::register(addr).is_some_and(|register| !quiet(register)) || self.watches(addr)
    }

    /// A read of a UART's or an I2C controller's FIFO takes a byte from it.
    fn load_moves_lines(&self, addr: u32) -> bool {
        blocks::register(addr).is_some_and(|register| match register & 0xfff {
            uart::FIFO => uart::BASES.contains(&(register & !0xfff)),
            i2c::DATA => i2c::BASES.contains(&(register & !0xfff)),
            _ => false,
        })
    }

    fn next_event(&mut self, now: Cycle) -> Option<Cycle> {
        self.soc.next_event(now)
    }

    fn yields(&self) -> bool {
        self.soc.steer || self.soc.asks
    }

    fn code_version(&self) -> Option<u64> {
        Some(self.soc.memory.code.version())
    }

    fn ram_word(&self, addr: u32) -> Option<u32> {
        match memory::place(addr) {
            Some(place @ Place::Sram(_)) => Some(self.soc.memory.read(place, Width::Word)),
            _ => None,
        }
    }

    /// SRAM, the ROM, and flash while no program or erase runs in it, which only a store starts.
    fn steady_word(&self, now: Cycle, addr: u32) -> bool {
        if flash::DATA.contains(&addr) || flash::CODE.contains(&addr) {
            return !self.soc.flash.is_busy(self.soc.tick(now));
        }
        matches!(memory::place(addr), Some(Place::Sram(_))) || memory::ROM.contains(&addr)
    }

    #[inline]
    fn tracks_load(&self, addr: u32) -> bool {
        blocks::register(addr).is_some_and(|r| {
            let w = r & !3;
            (w == pins::GPIO + pins::IN || w == pins::GPIO + pins::IN1)
                && self.soc.pins.has_unread(w == pins::GPIO + pins::IN1)
        })
    }

    fn note_kept(&mut self, now: Cycle, addr: u32, kept: u32) {
        if let Some(r) = blocks::register(addr) {
            let tick = self.soc.stamp(now);
            self.soc
                .pins
                .looked(tick, (r & !3) == pins::GPIO + pins::IN1, kept);
        }
    }

    fn peek_word(&self, addr: u32) -> Option<u32> {
        if let Some(place) = memory::place(addr) {
            return Some(self.soc.memory.read(place, Width::Word));
        }
        if memory::ROM.contains(&addr) {
            return self.soc.memory.rom_code(addr);
        }
        if let Some(word) = self.soc.memory.rom(self.step.core, addr, Width::Word) {
            return Some(word);
        }
        if (flash::DATA.contains(&addr) || flash::CODE.contains(&addr))
            && self.soc.dport.reads_flash(self.step.core, addr)
        {
            return self.soc.flash.word(self.step.core, addr);
        }
        None
    }
}
