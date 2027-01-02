//! What a microcontroller's chip crate implements so the engine can run it: [`Mcu`], what it
//! delivers through its USARTs and its TWI, the records it sends, and the faults and notes it
//! reports.
//!
//! Unstable. [docs/engine/mcu.md](../../../docs/engine/mcu.md) says what a chip implements
//! and what the engine keeps.

mod fault;
mod place;
mod sent;

use orbe_model::air::{Ack, AirFrame, Channel, Signal};
use orbe_model::{Drive, Quantity, Readings, Stop, Time};

pub use fault::{Crash, Fault, FlashRefusal, Note, Pc, ResetReason, Setting, Unsupported};
pub use place::{Caller, Doing, Place};
pub use sent::{
    BangClock, I2cEdge, I2cHold, I2cOp, I2cSent, I2cTargetWatches, I2cWatches, Sent, SentKind,
    SpiPins,
};

/// A hash of `value`'s Debug text, which compares two large states without holding the text.
pub fn digest(value: &impl std::fmt::Debug) -> u64 {
    use std::fmt::Write as _;
    use std::hash::Hasher as _;
    struct Digest(std::hash::DefaultHasher);
    impl std::fmt::Write for Digest {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.write(text.as_bytes());
            Ok(())
        }
    }
    let mut digest = Digest(std::hash::DefaultHasher::new());
    write!(digest, "{value:?}").expect("a digest takes any text");
    digest.0.finish()
}

/// A microcontroller on the circuit's clock: its CPUs, its memories and its peripherals behind
/// one image of output drives. `Clone` is the checkpoint, and the engine copies a chip only
/// onto a copy of the same chip, with `clone_from`.
///
/// The engine keeps the contract the run depends on:
/// - `run_until(limit)` runs from the last time it reached and stops at the first time in
///   `(reached, limit]` where its drives may change, it samples, a record it sent ends, or a
///   byte's stop bit ends on one of its USARTs. It returns `None` once it has done everything up
///   to `limit`. Two calls to `l1` then `l2` leave the state one call to `l2` does, as
///   [`same_run`](Mcu::same_run) compares it. All of a time's effects are one stop.
/// - A clocked chip runs to cycle `floor(limit_ps * f / 1e12)` and puts a stop at cycle `c` at
///   `ceil(c * 1e12 / f)` ps, counting from its clock domain's last frequency change.
/// - Only `run_until` changes the drives, the pull-downs and [`load`](Mcu::load). What `input`,
///   `sample` and `hear` cause comes at least 1 ps later, at a stop.
/// - `input`, `deliver`, `take_sent` and `take_aired` read nothing but the chip and their
///   arguments, so they take two equal chips to two equal chips.
pub trait Mcu: Clone + Send + std::fmt::Debug + 'static {
    /// The datasheet name of each USART it sends on. [`Frame::usart`] indexes this.
    const USARTS: &'static [&'static str];
    /// Whether it has a TWI master, whose phases [`deliver`](Self::deliver) hands over.
    const TWI: bool = false;
    /// Whether it sends records, which [`take_sent`](Self::take_sent) hands over.
    const SENDS: bool = false;
    /// The world quantities it reads at a sample, each when the scene declares it. None, unless
    /// it says otherwise.
    const WORLD: &'static [Quantity] = &[];

    /// The first time in `(reached, limit]` where the drives may change, it samples, a record it
    /// sent ends, or a byte's stop bit ends on one of its USARTs. `None` once everything up to
    /// `limit` is done.
    fn run_until(&mut self, limit: Time) -> Option<Stop>;
    /// One drive per output, in the order the engine built its outputs.
    fn drive(&self) -> &[Drive];
    /// Whether each output pulls down to the chip's own GND pin, in the order the engine built
    /// its outputs. Only an output whose drive is [`Drive::PullUp`] or [`Drive::Off`] pulls
    /// down, and one with [`Drive::PullUp`] then pulls to both rails. Like the drives, it
    /// changes only at a stop. A chip that never pulls down returns the default, which is empty.
    fn pulled_down(&self) -> &[bool] {
        &[]
    }
    /// Whether each output whose drive is [`Drive::PullUp`] uses its alternate (strong) pull-up
    /// resistor instead of the pad's weak one, in the order the engine built its outputs (such as
    /// the ESP32-S3 USB PHY's D+ pull-up on GPIO20). Like the drives, it changes only at a stop.
    /// A chip with only one pull-up per output keeps the default, which is empty.
    fn strong_pull_up(&self) -> &[bool] {
        &[]
    }
    /// The most [`Mcu::weaker`] says of any output.
    const WEAKEST: u8 = 0;
    /// How many times each output halves the strength of its stage, which doubles the resistance
    /// it drives high and low through each time, in the order the engine built its outputs (such
    /// as the ESP32's `FUN_DRV`, which halves it once at reset). Like the drives, it changes only
    /// at a stop. A chip whose stages have one strength keeps the default, which is empty.
    fn weaker(&self) -> &[u8] {
        &[]
    }
    /// Which of its own supply currents it draws now, as an index into the currents its part
    /// names, such as the ATmega328P's 1 while a reset holds it and 0 while it runs. Like the
    /// drives, it changes only at a stop. A chip that never says draws its first.
    fn load(&self) -> u8 {
        0
    }
    /// For each of up to two lines its host armed to run as records with a load that draws
    /// from the chip's supply at one level, such as `SCK` and `MOSI` of an ATmega328P's SPI
    /// master with a board's LED on them, how much more of the time from `from` to `to` the
    /// line would spend high on its edges than at the level it holds, from -1 to 1. At one
    /// instant, `to` at `from`, it is the share in force from there. The host draws the mean
    /// share from the chip's supply from each commit to the next stop, so a share that changes
    /// inside a byte takes no stop. `from` is at or after the last time [`Mcu::forget_held_shares`] named,
    /// and `to` at or before the time it reached. A chip that holds no such line gives 0.
    fn held_shares(&self, _from: Time, _to: Time) -> [f64; 2] {
        [0.0; 2]
    }
    /// Says that the host asks [`Mcu::held_shares`] about no time before `through` again, so
    /// the chip may drop what it kept for those times.
    fn forget_held_shares(&mut self, _through: Time) {}
    /// Whether the lines [`Mcu::held_shares`] gives run as records now, so it may hold a byte
    /// before its next stop. While they do not, every share is 0. A chip that holds no such
    /// line says `false`.
    fn runs_held(&self) -> bool {
        false
    }
    /// Whether a transfer is open on an I2C bus its host armed to run as records and asked for the
    /// lows of. A chip that holds no such bus says `false`.
    fn i2c_open(&self) -> bool {
        false
    }
    /// When `SCL` and `SDA` of an I2C bus its host armed to run as records would be low on their
    /// edges from `from` to `to`, as spans in order. One still low at `to` ends at `u64::MAX` ps.
    /// `from` is at or after the stop before the last, and `to` at or before the time it reached.
    fn i2c_low_spans(&self, _from: Time, _to: Time) -> [Vec<(Time, Time)>; 2] {
        [Vec::new(), Vec::new()]
    }
    /// Whether the maker's program has run by the last time it reached: past the reset, and past
    /// the bootloader or the system start-up that comes before it. It stays `true` through a
    /// later reset. A chip with nothing before its program returns the default, `true`.
    fn started(&self) -> bool {
        true
    }
    /// When this chip is still in a sleep its program entered with no wake source set and no
    /// watchdog left to reset it, when it entered that sleep and whether it is deep. `None` once
    /// it wakes, resets or loses power, and before its program starts.
    fn asleep_no_wake(&self) -> Option<AsleepNoWake> {
        None
    }
    /// Whether the maker's program has driven output `output`'s pin high or low at any stop so
    /// far, however briefly. A pull is no drive, and neither is what the bootloader or the
    /// system start-up did. A pin the chip's hardware makes a program hold at one level does not
    /// count, such as the `SS` of an ATmega328P's SPI master. It stays `true` through a later
    /// reset, and the bootloader or the start-up that runs again after one still does not count.
    /// A chip that never says drove none.
    fn drove(&self, _output: usize) -> bool {
        false
    }
    /// [`Mcu::drove`] of the program's run since the chip's last reset, whatever reset it. It
    /// starts over at the reset, by the next stop at the latest, and stays `false` until the
    /// program runs again and drives the pin.
    fn drove_since_reset(&self, _output: usize) -> bool {
        false
    }
    /// The latest `[scl, sda]` output pair each I2C controller started a transfer on since reset.
    fn i2c_buses(&self) -> [Option<[usize; 2]>; 2] {
        [None; 2]
    }
    /// Its watches' levels from `at` on, in the order the engine built its watches.
    fn input(&mut self, at: Time, levels: &[bool]);
    /// The volts of each of its samples at its stop at `at`, which asked for them, in the order
    /// the engine built its samples, and each of its [`WORLD`](Self::WORLD) quantities the scene
    /// declares, as it stands just before `at`. A chip that never asks takes none.
    fn sample(&mut self, _at: Time, _volts: &[f64], _world: &Readings) {}
    /// Which of its samples the stop it waits at reads, bit `k` for sample `k`, before
    /// [`sample`](Self::sample) answers it. An engine that says a pin was measured with nothing
    /// driving it asks. A chip that never says reads none.
    fn sampling(&self) -> u32 {
        0
    }
    /// Hands over each byte a USART sent whose stop bit ended at or before `through`, in the
    /// order they ended on each USART, and each TWI phase that ended by then, in the order they
    /// ended.
    fn deliver(&mut self, through: Time, sent: impl FnMut(Frame), saw: impl FnMut(Phase));
    /// Hands over each record it sent at the stop `run_until` last returned with `record` set,
    /// in the order it sent them. Each ends at that stop.
    fn take_sent(&mut self, _sent: impl FnMut(Sent)) {}
    /// The bytes the targets answered on MISO for an SPI record it sent that ended at `at`, one
    /// for each byte the record reads, or the byte they answered an I2C record that reads. The
    /// engine calls this once for each record that reads, in the order `take_sent` gave them, at
    /// that stop before the chip runs on. A byte no target drives is `0xFF`. A chip whose records
    /// never read keeps the default, which does nothing.
    fn answered(&mut self, _at: Time, _miso: &[u8]) {}
    /// The records it started by `at` and has not ended, where the run ends at `at` and every
    /// stop up to `at` has landed. `self` is the committed chip, and `ahead` its copy run on
    /// from there.
    fn in_flight(&self, _ahead: &Self, _at: Time) -> Vec<Sent> {
        Vec::new()
    }
    /// Whether `self` and `other`, one chip run from one state to one limit in different calls,
    /// hold the same run. A debug build checks a fast path with it. The default compares their
    /// [`digest`]s. A chip whose calls leave something no later output reads, such as an id a
    /// cache keys on, leaves that out.
    fn same_run(&self, other: &Self) -> bool {
        digest(self) == digest(other)
    }
    /// Whether it has a radio, which makes it a station on the air for its whole run. It does
    /// not change while the chip runs. A chip with no radio keeps the default, which has none.
    fn radio(&self) -> bool {
        false
    }
    /// The channel its radio listens on now, or `None` while its RF is off. A chip with no
    /// radio keeps the default, which never listens.
    fn tuned(&self) -> Option<Channel> {
        None
    }
    /// Whether it can use a network its radio joined. An access point keeps a station that went to
    /// sleep, lost its supply or started over without a word, and such a chip has no link of its
    /// own. A radio that rests between beacons keeps its link. A chip with no radio keeps the
    /// default.
    fn linked(&self) -> bool {
        false
    }
    /// Hands over the frame it put on the air that ended at the stop `run_until` last returned
    /// with `record` set, if one did. A radio sends one frame at a time, so at most one ends at a
    /// stop. A chip with no radio keeps the default, which sends none.
    fn take_aired(&mut self, _aired: impl FnMut(AirFrame)) {}
    /// Another station's frame on the channel it is [`tuned`](Self::tuned) to, which ended at
    /// `at`, heard at `signal`. It returns whether it acknowledges it. What the frame causes
    /// comes at least 1 ps later, at a stop. A chip with no radio keeps the default, which hears
    /// nothing and acknowledges nothing.
    fn hear(&mut self, _at: Time, _frame: &AirFrame, _signal: Signal) -> Ack {
        Ack::None
    }
    /// Whether any station acknowledged the frame it put on the air that ended at `at`. The
    /// engine hands this over at that stop before the chip runs on, as it does
    /// [`answered`](Self::answered). A chip with no radio keeps the default, which does nothing.
    fn acked(&mut self, _at: Time, _ack: Ack) {}
    /// The fault that ended its run, and its time. The engine stops the run at the first.
    fn fault(&self) -> Option<(Time, Fault)> {
        None
    }
    /// The time the firmware first read output `output`'s pin as a digital input since the
    /// pin's drive last turned off, as far as the chip has run. A read while the drive is not
    /// off reads a held level, so it does not count. Once the drive is no longer off, it is
    /// still the read of the stretch that just ended. A chip that never says reads none, and
    /// the engine checks no input of it.
    fn read(&self, _output: usize) -> Option<Time> {
        None
    }
    /// The outputs [`read`](Self::read) is ever asked of, named once before the run. A chip may
    /// leave the reads of any other pin out, so a load that could tell nothing new costs nothing.
    fn reads_asked(&mut self, _outputs: &[usize]) {}
    /// Where each of its CPUs that runs a program stands now. Reading it changes nothing, so a run
    /// that is asked is the run that is not. A chip that never says names none.
    fn places(&self, _saw: impl FnMut(Place)) {}
    /// What it noted at or before `through`, each at its time, in the order the engine reports
    /// them.
    fn notes(&self, _through: Time) -> Vec<(Time, Note)> {
        Vec::new()
    }
}

/// A sleep a chip is still in with no wake source set, so only its reset pin or its supply
/// starts it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsleepNoWake {
    /// When the chip entered the sleep.
    pub at: Time,
    /// Whether the sleep is deep rather than light.
    pub deep: bool,
}

/// A byte one of a chip's USARTs sent, its start bit and the end of its stop bit on the run's
/// clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// The index in its chip's [`Mcu::USARTS`].
    pub usart: u8,
    pub byte: u8,
    pub start: Time,
    pub end: Time,
}

/// A phase a chip's TWI master saw, its first bus change and its end on the run's clock, and
/// how many phases the chip delivered before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub phase: I2cPhase,
    pub start: Time,
    pub end: Time,
    pub count: u64,
}

/// What a phase was on the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cPhase {
    Start,
    RepeatedStart,
    /// SLA+R/W. `ack` is the target's acknowledge.
    Address {
        address: u8,
        read: bool,
        ack: bool,
    },
    /// A data byte. On a write `ack` is the target's acknowledge, on a read the master's.
    Data {
        byte: u8,
        read: bool,
        ack: bool,
    },
    Stop,
    ArbitrationLost,
    BusError,
}
