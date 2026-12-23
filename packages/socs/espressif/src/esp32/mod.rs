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
mod analog;
mod blocks;
mod buses;
mod cores;
mod dport;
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
mod rmt;
mod rom;
mod rtc;
mod sha;
mod soc;
mod spi;
mod timers;
mod uart;
mod watchdog;

use std::sync::Arc;

use orbe_xtensa::Stop;

use cores::{Cores, Early};
use flash::Flash;
use soc::Soc;

pub use blocks::Refused;
pub use efuse::Revision;
pub use rtc::ResetCause;
pub use soc::{PadChange, Why};
pub use spi::{SpiPads, Transfer};

pub use crate::s3::{CoreId, FlashRefusal, PadDrive, TICK_HZ, Tick};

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
    /// SPI2 or SPI3 sent bytes by this tick that [`Esp32::take_transfer`] has whole.
    Transfer(Tick),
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
    fault: Option<Fault>,
    /// The bytes the run halted at last.
    told: Option<Transfer>,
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
        Esp32 {
            cores: Cores::new(&soc),
            soc,
            resets: Vec::new(),
            fault: None,
            told: None,
        }
    }

    /// The tick through which the chip has run.
    pub fn tick(&self) -> Tick {
        self.soc.time(self.cores.reached())
    }

    /// The resets of the whole chip so far, power-on apart. IDF's `esp_restart` is none of them,
    /// since it resets the CPUs one by one.
    pub fn resets(&self) -> &[(Tick, ResetCause)] {
        &self.resets
    }

    /// The flash's bytes as the sketch has left them, which a later power-on can start from.
    pub fn flash(&self) -> Vec<u8> {
        self.soc.flash.image()
    }

    /// What `pad`, which has a net, does to it.
    pub fn drive(&self, pad: u8) -> PadDrive {
        self.soc.drive(pad)
    }

    /// Sets the level of `pad`'s net from `at` on. It takes effect no earlier than the last tick
    /// a part of the chip saw, which is a few cycles past [`Esp32::tick`] at the most.
    pub fn input(&mut self, at: Tick, pad: u8, level: bool) {
        self.soc.input(at, pad, level);
    }

    /// Gives the conversion a [`Halt::Sample`] told of the voltage of `pad`'s net, `volts` against
    /// GND.
    pub fn sample(&mut self, pad: u8, volts: f64) {
        self.soc.adc.sample(pad, volts);
    }

    /// Has the run halt once at each SPI transfer in place of at every edge of SCK and MOSI, which
    /// rest while it lasts. It holds for the transfers with SCK on a pad of `clocks`, which are
    /// the pads whose net clocks a part that takes whole bytes and gives none back. `frames` are
    /// the pads that hold such a part's CS or reset, after whose moves it counts a byte's bits
    /// anew. Nothing is told whole at first.
    ///
    /// The bytes come out as the edges would give them. Where a pad with a net moves in the middle
    /// of a transfer, the bytes sent by then are told before it moves. A transfer shows its edges
    /// in mode 1 or 2, with a part of a byte, where a part of the chip watches one of its pads, or
    /// where a line of its is inverted or on several pads.
    pub fn tell_transfers(&mut self, clocks: &[u8], frames: &[u8]) {
        let bits = |pads: &[u8]| pads.iter().fold(0, |bits, pad| bits | 1 << pad);
        self.soc.tell_transfers(bits(clocks), bits(frames));
    }

    /// The bytes the last [`Halt::Transfer`] told of.
    pub fn take_transfer(&mut self) -> Transfer {
        self.told.take().expect("a transfer the run halted at")
    }

    /// The bytes UART `uart` has sent since the last call, each with the end of its stop bits.
    pub fn take_sent(&mut self, uart: usize) -> Vec<(Tick, u8)> {
        self.soc.uarts[uart].take_sent()
    }

    /// Runs through `limit`, or to the first halt before it.
    ///
    /// The cores run to the next watchdog reset or the next edge a peripheral sends to a net at the
    /// most, and return after a store that asks for a reset, changes the clock, brings a reset
    /// nearer, changes a pad with a net or starts the ADC. Where they return depends on the steps alone, so a run
    /// split at any limits is the same run.
    pub fn run_until(&mut self, limit: Tick) -> Option<Halt> {
        loop {
            self.soc.settle(self.cores.reached());
            let sample = self.soc.adc.waits().filter(|&(at, _)| at <= limit);
            let reached = self.tick().min(limit);
            let until = sample.map_or(limit, |(at, _)| at);
            let change = self.soc.changes.front().map_or(until, |change| change.at);
            // Bytes told at a pad's move come before it.
            if let Some(told) =
                (self.soc.buses.told).pop_front_if(|told| told.end <= change.min(until))
            {
                let at = told.end;
                self.told = Some(told);
                return Some(Halt::Transfer(at));
            }
            if let Some(change) = self.soc.changes.front().filter(|change| change.at <= until) {
                let change = *change;
                self.soc.changes.pop_front();
                return Some(Halt::Change(change));
            }
            if let Some((at, pad)) = sample.filter(|&(at, _)| at == until) {
                return Some(Halt::Sample(at, pad));
            }
            if self.fault.is_some() {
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
            let until = self.soc.clock.cycle_after(end.min(Tick(limit.0 + 1)));
            let early = self.cores.run_until(&mut self.soc, until);
            let now = self.tick();
            if let Some(Early::Stopped(core, stop)) = early {
                let why = match stop {
                    Stop::Unimplemented(missing) => Why::Core(missing),
                    _ => self.soc.fault.take().expect("a stop has a reason"),
                };
                let pc = self.cores.pc(core);
                let fault = Fault { core, pc, why };
                self.fault = Some(fault);
                return Some(Halt::Fault(now, fault));
            }
            if let Some(cause) = self.soc.chip_reset.take() {
                self.reset(cause);
            }
        }
        None
    }

    /// Resets the chip where the cores stand.
    fn reset(&mut self, cause: ResetCause) {
        let at = self.cores.reached();
        let now = self.tick();
        let recorded = [CoreId::Pro, CoreId::App].map(|id| self.cores.pc(id));
        let cause = self.soc.reset(cause, at);
        self.resets.push((now, cause));
        self.soc.dport.recorded = recorded;
        self.cores.reset(&self.soc, at);
    }
}

#[cfg(test)]
mod tests;
