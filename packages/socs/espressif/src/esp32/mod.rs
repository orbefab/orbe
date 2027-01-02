//! The classic ESP32: two LX6 cores, their memories and the parts of the chip a stock Arduino
//! sketch uses.
//!
//! The chip starts as the real one does, at the reset vector of the mask ROM Espressif
//! publishes: revision 0's, which revision 1 chips also carry, or revision 3's. Nothing here
//! loads an app: the ROM reads the bootloader from flash, and the bootloader the app.
//!
//! The chip takes the S3's timeline, flash and core order from [`crate::s3`] where they fit.
//! A part of the chip no model runs ends the run with an error that names it.

mod adc;
mod aes;
mod analog;
mod blocks;
mod bridge;
mod buses;
mod cores;
mod dport;
mod draw;
mod efuse;
mod flash;
mod i2c;
mod kept;
mod ledc;
mod matrix;
mod memory;
mod motor;
mod outputs;
mod pcnt;
mod pins;
mod records;
mod rmt;
mod rom;
mod rsa;
mod rtc;
mod sensors;
mod sha;
mod soc;
mod spi;
mod timers;
mod uart;
mod watchdog;
mod wifi;
mod wire;

use std::sync::Arc;

use orbe_mcu::Place;
use orbe_xtensa::{Stop, Width};

use cores::{Cores, Early};
use flash::Flash;
use soc::Soc;

use crate::host::Program;
use crate::sleep::{Next, Sleeping};

pub use blocks::Refused;
pub use bridge::{BROWN_OUT_V, Bridge, PINS, adc_pad};
pub use draw::Load;
pub use efuse::Revision;
pub use records::{Events, Record};
pub use rtc::ResetCause;
pub use soc::{PadChange, Why};
pub use spi::{SpiPads, Transfer};
pub use uart::Sent;

use crate::s3::i2c::Armed;
use crate::s3::wifi::{Frame, Heard, Radio};
pub use crate::s3::{
    CoreId, Crash, CrashKind, FlashRefusal, Modulation, PadDrive, Speed, TICK_HZ, Tick, Train,
};

/// What a chip starts from.
#[derive(Clone, Debug)]
pub struct Boot<'a> {
    pub revision: Revision,
    /// Espressif's ROM ELF for that revision.
    pub rom: &'a [u8],
    /// The whole flash: 1, 2, 4, 8 or 16 MB, with the bootloader at `0x1000`.
    pub flash: Arc<[u8]>,
    /// The GPIO numbers of the pads with a net. The run halts at each change of their drive.
    pub nets: &'a [u8],
}

/// Why the run ended: the core and the PC of the instruction that ended it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub core: CoreId,
    pub pc: u32,
    pub why: Why,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let core = match self.core {
            CoreId::Pro => "PRO",
            CoreId::App => "APP",
        };
        write!(f, "{}, at PC {:#010x} on the {core} CPU", self.why, self.pc)
    }
}

/// What the run came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    /// A pad with a net changed what it does to it.
    Change(PadChange),
    /// The ADC began a conversion of this pad at this tick. [`Esp32::sample`] gives it the pad's
    /// voltage, and the run halts here again until it does.
    Sample(Tick, u8),
    /// A part of the chip sent something by this tick that [`Esp32::take_record`] has whole.
    Record(Tick),
    /// The stop bits of a byte a UART sent ended at this tick. Only a run that
    /// [`Esp32::hear_serial`] asked for it halts here.
    Sent(Tick),
    /// What the chip draws changed at this tick, as [`Esp32::load`] now says. Only a run that
    /// [`Esp32::follow_load`] asked for it halts here.
    Load(Tick),
    /// A frame the radio sent ended at this tick.
    Aired(Tick),
    /// The chip did something the model does not, at this tick. It runs no further.
    Fault(Tick, Fault),
}

/// The chip.
#[derive(Clone, Debug)]
pub struct Esp32 {
    soc: Soc,
    cores: Cores,
    /// Each reset of the whole chip, power-on apart.
    resets: Vec<(Tick, ResetCause)>,
    crashes: Vec<Crash>,
    fault: Option<Fault>,
    /// A frame the radio could not receive, until the run ends for it.
    unheard: Option<(Tick, Fault)>,
    /// What was sent whole that the run halted at last, and the I2C controller that waits for an
    /// answer to it.
    told: Option<Record>,
    asks: Option<buses::Part>,
    /// The sleep it is in, while its cores stand.
    sleeping: Option<Sleeping>,
    /// What it draws from its last [`Halt::Load`] on.
    drawn: Load,
}

impl Esp32 {
    /// The chip as its supply comes up, or what is wrong with what it starts from.
    pub fn power_on(boot: &Boot) -> Result<Esp32, String> {
        let flash = Flash::new(boot.flash.clone())?;
        Ok(Esp32::from_soc(Soc::new(
            rom::Rom::from_elf(boot.rom)?,
            flash,
            boot.revision,
            boot.nets,
        )))
    }

    fn from_soc(soc: Soc) -> Esp32 {
        let mut chip = Esp32 {
            cores: Cores::new(&soc),
            soc,
            resets: Vec::new(),
            crashes: Vec::new(),
            fault: None,
            unheard: None,
            told: None,
            asks: None,
            sleeping: None,
            drawn: Load::Off,
        };
        if chip.soc.draws {
            chip.cores.follow_waits();
        }
        chip.drawn = chip.load_at(Tick(0));
        chip
    }

    /// Has the run halt at each change of what the chip draws, which costs it a stop where a core
    /// starts and ends a wait. Call it before the chip runs.
    pub fn follow_load(&mut self) {
        self.soc.draws = true;
        self.cores.follow_waits();
        self.drawn = self.load_at(Tick(0));
    }

    /// Where each core stands, as [`orbe_mcu::Mcu::places`] says.
    pub(crate) fn places(&self, saw: impl FnMut(Place)) {
        let word = |addr| match memory::place(addr) {
            Some(place @ memory::Place::Sram(_)) if addr % 4 == 0 => {
                Some(self.soc.memory.read(place, Width::Word))
            }
            _ => None,
        };
        self.cores.places(word, saw);
    }

    /// What it draws from its supply, as a row of the datasheet's current tables, from its last
    /// halt on.
    pub fn load(&self) -> Load {
        self.drawn
    }

    /// The row it stands in at `at`, where its cores are: a sleep, a frame on the air, the radio
    /// receiving, then its CPUs.
    fn load_at(&self, at: Tick) -> Load {
        match self.sleeping {
            Some(asleep) if asleep.deep => return Load::DeepSleep,
            Some(_) => return Load::LightSleep,
            None => {}
        }
        if let Some(radio) = self.soc.radio() {
            if let Some(rate) = radio.on_air(at) {
                return Load::Tx(Modulation::of(rate));
            }
            if radio.tuned().is_some() {
                return Load::Rx;
            }
        }
        Load::Cpu {
            clock: Speed::of(self.soc.clock.source),
            running: self.cores.counted(),
        }
    }

    /// Gives the chip its Wi-Fi radio, before it runs. A sketch that starts the radio of a chip
    /// without it ends the run.
    pub fn use_radio(&mut self) {
        self.soc.use_radio(Tick(0));
    }

    /// Whether the chip was built with its Wi-Fi radio.
    pub fn has_radio(&self) -> bool {
        self.soc.radio().is_some()
    }

    /// The channel the radio is tuned to, 1 to 14.
    pub fn tuned(&self) -> Option<u8> {
        self.soc.radio().and_then(Radio::tuned)
    }

    /// Whether the station can use a network it joined, as [`Radio::linked`] says.
    pub(crate) fn linked(&self) -> bool {
        self.soc.radio().is_some_and(Radio::linked)
    }

    /// The frame whose end the last [`Halt::Aired`] told of, once.
    pub(crate) fn take_aired(&mut self) -> Option<Frame> {
        self.soc.radio_mut().and_then(Radio::take_aired)
    }

    /// Whether any station acknowledged the frame that ended at the last [`Halt::Aired`].
    pub(crate) fn acked(&mut self, ack: orbe_model::air::Ack) {
        if let Some(radio) = self.soc.radio_mut() {
            radio.acked(ack);
        }
    }

    /// The radio hears `frame`, which ended at `at`, and returns whether the MAC acknowledges it.
    /// One the model can't receive ends the run at `at`.
    pub(crate) fn hear(&mut self, at: Tick, frame: Heard<'_>) -> bool {
        if self.sleeping.is_some() {
            return false;
        }
        self.soc.hear(at, frame).unwrap_or_else(|setting| {
            let core = CoreId::Pro;
            let pc = self.cores.pc(core);
            let why = Why::Refused(Refused::Setting(wifi::PART, setting));
            self.unheard.get_or_insert((at, Fault { core, pc, why }));
            false
        })
    }

    /// The supply stands under the brown-out detector's levels of `under` from `at` on, bit `k`
    /// for level `k`, as [`Esp32::input`] sets a pad's.
    pub fn supply(&mut self, at: Tick, under: u8) {
        self.soc.supply(at, under, self.sleeping.is_some());
    }

    /// The tick through which the chip has run.
    pub fn tick(&self) -> Tick {
        match &self.sleeping {
            Some(asleep) => asleep.reached,
            None => self.soc.time(self.cores.reached()),
        }
    }

    /// The resets of the whole chip so far, power-on apart. IDF's `esp_restart` is none of them,
    /// since it resets the CPUs one by one.
    pub fn resets(&self) -> &[(Tick, ResetCause)] {
        &self.resets
    }

    /// Each crash of the program so far, in order.
    pub fn crashes(&self) -> &[Crash] {
        &self.crashes
    }

    /// The flash's bytes as the sketch has left them, which a later power-on can start from.
    pub fn flash(&self) -> Vec<u8> {
        self.soc.flash.image()
    }

    /// What `pad`, which has a net, does to it.
    pub fn drive(&self, pad: u8) -> PadDrive {
        self.soc.drive(pad)
    }

    /// How many times `pad`'s drive strength is halved from the strongest, 0 where it does not
    /// drive.
    pub fn weaker(&self, pad: u8) -> u8 {
        self.soc.weaker(pad)
    }

    /// Sets the level of `pad`'s net from `at` on. It takes effect no earlier than the last tick
    /// a part of the chip saw, which is a few cycles past [`Esp32::tick`] at the most.
    pub fn input(&mut self, at: Tick, pad: u8, level: bool) {
        if let Some(asleep) = &mut self.sleeping {
            let up = self.soc.input_asleep(at, pad, level);
            asleep.look(at, up, rtc::runs(asleep, at));
            return;
        }
        self.soc.input(at, pad, level);
    }

    /// Gives the conversion a [`Halt::Sample`] told of the voltage of `pad`'s net, `volts` against
    /// GND.
    pub fn sample(&mut self, pad: u8, volts: f64) {
        self.soc.adc.sample(pad, volts);
    }

    /// The pad whose voltage a conversion waits for.
    pub(crate) fn samples(&self) -> Option<u8> {
        self.soc.adc.waits().map(|(_, pad)| pad)
    }

    /// Has the run halt once at each SPI transfer in place of at every edge of SCK and MOSI, which
    /// rest while it lasts. It holds for the transfers with SCK on a pad of `clocks`, which are
    /// the pads whose net clocks a part that takes whole bytes. `frames` are the pads that hold such
    /// a part's CS or reset, after whose moves it counts a byte's bits anew. `answers` are those of
    /// `clocks` whose part answers on MISO, such as an SD card. A transfer there that reads waits
    /// for [`Esp32::answered`]. Nothing is told whole at first.
    ///
    /// The bytes come out as the edges would give them. Where a pad with a net moves in the middle
    /// of a transfer, the bytes sent by then are told before it moves. A transfer shows its edges
    /// in mode 1 or 2, with a part of a byte, where a part of the chip watches one of its pads, or
    /// where a line of its is inverted or on several pads.
    pub fn tell_transfers(&mut self, clocks: &[u8], frames: &[u8], answers: &[u8]) {
        let bits = |pads: &[u8]| pads.iter().fold(0, |bits, pad| bits | 1 << pad);
        self.soc.tell_transfers([clocks, frames, answers].map(bits));
    }

    /// Has the run halt once at each RMT send to a pad of `pads`, as it ends, in place of at every
    /// edge. They are the pads whose net goes only to parts that take its levels whole. A send
    /// shows its edges where it goes on for ever, a part of the chip watches the pad, or the pad is
    /// one of several, inverted or an open drain.
    pub fn tell_pulses(&mut self, pads: &[u8]) {
        let pads = pads.iter().fold(0, |bits, pad| bits | 1 << pad);
        self.soc.tell_pulses(pads);
    }

    /// Has the I2C buses on `pads`, each a pad of SCL and one of SDA, told by their events in
    /// place of their edges, each transfer held to `hold`. Such a bus rests while a controller of
    /// the chip has both pads, and a record that reads waits for [`Esp32::answered`]. In any other
    /// use the pads move as ever.
    pub fn hold_i2c(&mut self, pads: Vec<(u8, u8)>, hold: orbe_mcu::I2cHold) {
        // Its pads read an unfed line low themselves.
        self.soc.hold_i2c(Armed::new(pads, hold));
    }

    /// The pads of each bus [`Esp32::hold_i2c`] armed.
    pub(crate) fn i2c_armed(&self) -> &[(u8, u8)] {
        let armed = self.soc.buses.armed.as_ref();
        armed.map_or(&[], |armed| &armed.pads)
    }

    /// The pads of each of those buses a controller has now.
    pub(crate) fn i2c_driven(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        self.soc.buses.driven()
    }

    /// The pads currently routed to HSPI or VSPI clock outputs, one bit per pad.
    pub(crate) fn spi_clock_pads(&self) -> u64 {
        self.soc.spi_clock_pads()
    }

    pub(crate) fn i2c_buses(&self) -> [Option<(u8, u8)>; 2] {
        self.soc.buses.i2c_buses()
    }

    /// What the last [`Halt::Record`] told of.
    pub fn take_record(&mut self) -> Record {
        self.recorded().expect("a record the run halted at")
    }

    /// [`Esp32::take_record`], or `None` where the last halt was of another kind.
    pub(crate) fn recorded(&mut self) -> Option<Record> {
        self.told.take()
    }

    /// What the targets answered the record the run halted at last.
    pub fn answered(&mut self, answer: &[u8]) {
        if let Some(part) = self.asks.take() {
            self.soc.buses.answered(part, answer);
        }
    }

    /// What is being sent whole at `now`, as far as it went.
    pub(crate) fn cut(&mut self, now: Tick) -> impl Iterator<Item = Record> + '_ {
        self.soc.cut(now);
        self.soc.buses.told.drain(..)
    }

    /// Has the run halt where the stop bits of each byte a UART sends end.
    pub fn hear_serial(&mut self) {
        self.soc.hears = true;
    }

    /// The next byte UART `uart` sent by `through` that no call has taken yet.
    pub fn next_sent(&mut self, uart: usize, through: Tick) -> Option<Sent> {
        self.soc.uarts[uart].next_sent(through)
    }

    /// Burns the factory's MAC address, `mac`, before the chip runs.
    pub fn use_mac(&mut self, mac: [u8; 6]) {
        self.soc.efuse.mac = mac;
    }

    /// When the program or erase the flash is in the middle of at `now` ends.
    pub(crate) fn flash_busy_until(&self, now: Tick) -> Option<Tick> {
        self.soc.flash.busy_until(now)
    }

    /// Has the chip start with its flash in the middle of a program or an erase through `until`.
    pub(crate) fn hold_flash(&mut self, until: Tick) {
        self.soc.flash.hold_busy(until);
    }

    /// Takes the chip's power away and gives it back: the chip as [`Esp32::power_on`] made it, with
    /// the bytes the flash now has and what the host set since. The flash is idle.
    pub(crate) fn power_cycle(&mut self) {
        let radio = self.has_radio();
        *self = Esp32::from_soc(self.soc.cold());
        if radio {
            self.use_radio();
        }
    }

    /// When the program first read `pad` as an input since the pad last stopped driving and pulling.
    pub(crate) fn off_read(&self, pad: u8) -> Option<Tick> {
        self.soc.off_read(pad)
    }

    /// Whether FreeRTOS has run its tick on a core.
    pub(crate) fn os_ticks(&self) -> bool {
        self.cores.os_ticks()
    }

    /// When the chip is in a sleep with no wake source set and no RTC watchdog left to reset it:
    /// the tick it entered the sleep and whether it is deep.
    pub(crate) fn asleep_no_wake(&self) -> Option<(Tick, bool)> {
        let asleep = self.sleeping?;
        let sources = self.soc.rtc.wake_sources().ok()?;
        let wakes = crate::sleep::any_wake(
            sources,
            self.soc.rtc.ext1_pads(),
            self.soc.pins.has_light_sleep_wake(),
            false,
        );
        (self.fault.is_none() && !wakes && self.soc.rtc.resets_asleep().is_none())
            .then_some((asleep.entered, asleep.deep))
    }

    /// How its program stands, for a [`Drove`] that counts from `boot`.
    pub(crate) fn program(&self, boot: Tick) -> Program {
        Program {
            booted: self.cores.booted(),
            ran: self.cores.ran_since(boot),
            runs: self.cores.ticks(),
        }
    }

    /// Makes it a copy of `source`, as `clone_from` does. Its cores keep the instructions they
    /// decoded where `source` holds the same code, which spares a rewind decoding it again.
    pub(crate) fn copy_from(&mut self, source: &Esp32) {
        let same = self.soc.memory.code.same(&source.soc.memory.code);
        let decodes = same.then(|| self.cores.take_decodes());
        let ahead = std::mem::take(&mut self.cores.ahead);
        self.clone_from(source);
        self.cores.ahead = ahead;
        if let Some(decodes) = decodes {
            self.cores.put_decodes(decodes);
        }
    }

    /// Takes what in `other`, the same chip run to the same limit in other calls, no later output
    /// reads.
    pub(crate) fn take_bookkeeping(&mut self, other: &Esp32) {
        self.soc.take_bookkeeping(&other.soc);
    }

    /// The bytes UART `uart` has sent since the last call, each with the end of its stop bits.
    pub fn take_sent(&mut self, uart: usize) -> Vec<(Tick, u8)> {
        self.soc.uarts[uart].take_sent()
    }

    /// Runs through `limit`, or to the first halt before it.
    ///
    /// The cores run to the next watchdog reset, the next edge a peripheral sends to a net or the
    /// next count of running cores at the most, and return after a store that asks for a reset,
    /// changes the clock, brings a reset nearer, changes a pad with a net or starts the ADC. Where
    /// they return depends on the steps alone, so a run split at any limits is the same run.
    pub fn run_until(&mut self, limit: Tick) -> Option<Halt> {
        loop {
            if self.sleeping.is_none() {
                self.soc.settle(self.cores.reached());
                self.cores.settle(self.tick(), &mut self.soc);
            }
            if (self.soc.redrawn).is_some_and(|at| self.load_at(at) == self.drawn) {
                self.soc.redrawn = None;
            }
            // The start of a frame the run has not been told of.
            let starts = (self.soc.radio().and_then(Radio::start))
                .filter(|_| self.soc.draws && !matches!(self.drawn, Load::Tx(_)));
            if let Some((at, fault)) = self.unheard.take() {
                self.fault = Some(fault);
                return Some(Halt::Fault(at, fault));
            }
            let redrawn = self.soc.redrawn.or(starts).filter(|&at| at <= limit);
            let sample = self.soc.adc.waits().filter(|&(at, _)| at <= limit);
            let reached = self.tick().min(limit);
            let until = sample.map_or(limit, |(at, _)| at);
            let until = redrawn.map_or(until, |at| at.min(until));
            let aired = self.soc.radio().and_then(Radio::end);
            let until = aired.map_or(until, |at| at.min(until));
            // Bytes told at a pad's move come before it, and it before a byte that ends then.
            let ended = self.soc.ended.front().map_or(until, |&at| at.min(until));
            let change = self.soc.changes.front().map_or(ended, |change| change.at);
            if let Some(told) =
                (self.soc.buses.told).pop_front_if(|told| told.end() <= change.min(ended))
            {
                let at = told.end();
                self.asks = match &told {
                    Record::I2c(events) if events.reads() => Some(buses::Part::I2c(events.i2c)),
                    Record::Spi(transfer) if transfer.asks => Some(buses::Part::Spi(transfer.spi)),
                    _ => None,
                };
                self.told = Some(told);
                return Some(Halt::Record(at));
            }
            if let Some(change) = self.soc.changes.front().filter(|change| change.at <= ended) {
                let change = *change;
                self.soc.changes.pop_front();
                return Some(Halt::Change(change));
            }
            if let Some(at) = self.soc.ended.pop_front_if(|&mut at| at <= until) {
                return Some(Halt::Sent(at));
            }
            if let Some(at) = redrawn.filter(|&at| at == until && at <= reached) {
                self.soc.redrawn = None;
                self.drawn = self.load_at(at);
                return Some(Halt::Load(at));
            }
            if let Some((at, pad)) = sample.filter(|&(at, _)| at == until) {
                return Some(Halt::Sample(at, pad));
            }
            if let Some(at) = aired.filter(|&at| at <= reached) {
                self.soc.radio_mut().expect("a radio").report(at);
                self.drawn = self.load_at(at);
                return Some(Halt::Aired(at));
            }
            if self.fault.is_some() {
                break;
            }
            if let Some(asleep) = self.sleeping {
                if self.sleep_through(asleep, limit) {
                    continue;
                }
                break;
            }
            let reset = self.soc.resets_at();
            if let Some((_, cause)) = reset.filter(|&(at, _)| at <= reached) {
                self.reset(cause);
                continue;
            }
            if self.tick() > limit {
                break;
            }
            let change = self.soc.promise();
            let end = reset.map_or(change, |(at, _)| at.min(change));
            let end = self.cores.settles().map_or(end, |at| at.min(end));
            let end = aired.map_or(end, |at| at.min(end));
            let end = starts.map_or(end, |at| at.min(end));
            let until = self.soc.clock.cycle_after(end.min(Tick(limit.0 + 1)));
            let early = self.cores.run_until(&mut self.soc, until);
            let now = self.tick();
            self.crashes.extend(self.cores.crash.take());
            if let Some(Early::Stopped(core, stop)) = early {
                let pc = self.cores.pc(core);
                let why = match stop {
                    Stop::Unimplemented(missing) => self
                        .soc
                        .lost_wake_stub(pc, self.cores.raised_at(core))
                        .map_or(Why::Core(missing), Why::Refused),
                    _ => self.soc.fault.take().expect("a stop has a reason"),
                };
                let fault = Fault { core, pc, why };
                self.fault = Some(fault);
                return Some(Halt::Fault(now, fault));
            }
            if let Some(cause) = self.soc.chip_reset.take() {
                self.reset(cause);
            } else if let Some(deep) = self.soc.sleep_asked.take() {
                let at = self.cores.reached();
                self.sleeping = Some(self.soc.fall_asleep(deep, at));
            }
        }
        None
    }

    /// Runs the sleep `asleep` to the next thing that happens in it by `limit`, or returns false
    /// where nothing does.
    fn sleep_through(&mut self, mut asleep: Sleeping, limit: Tick) -> bool {
        let next = asleep.next();
        let at = match next {
            Next::Look(at) | Next::Wake(at, _) => at,
            Next::Never => Tick(u64::MAX),
        };
        let reset = self.soc.rtc.resets_asleep();
        if let Some((due, cause)) = reset.filter(|&(due, _)| due <= at.min(limit)) {
            self.wake(asleep, due, 0);
            self.reset(cause);
        } else if at > limit {
            asleep.reached = Tick(limit.0 + 1);
            self.sleeping = Some(asleep);
            return false;
        } else if let Next::Wake(_, sources) = next {
            self.wake(asleep, at, sources);
            if asleep.deep {
                self.reset(ResetCause::DeepSleep);
            }
        } else {
            asleep.reached = at;
            asleep.look(at, self.soc.wakes(at), rtc::runs(&asleep, at));
            self.sleeping = Some(asleep);
        }
        true
    }

    /// Ends the sleep `asleep` at `at`, for `sources`.
    fn wake(&mut self, asleep: Sleeping, at: Tick, sources: u32) {
        self.sleeping = None;
        self.soc.wake(&asleep, at, sources, self.cores.reached());
        self.cores.recounted();
    }

    /// Resets the chip where the cores stand.
    fn reset(&mut self, cause: ResetCause) {
        let at = self.cores.reached();
        let now = self.tick();
        let recorded = [CoreId::Pro, CoreId::App].map(|id| self.cores.pc(id));
        let cause = self.soc.reset(cause, at);
        self.resets.push((now, cause));
        self.soc.dport.recorded = recorded;
        self.cores.reset(&mut self.soc, at);
        self.crashes.extend(self.cores.crash.take());
    }
}

#[cfg(test)]
mod tests;
