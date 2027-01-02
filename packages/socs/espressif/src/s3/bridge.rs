//! The ESP32-S3 on the `orbe-mcu` contract. Each GPIO the host wires becomes an output and a
//! watch around [`Esp32s3`], its console is the `USB_SERIAL_JTAG` USART and each UART byte is
//! `UART0`, `UART1` or `UART2`, each SPI2 transfer its lines take whole is a `Spi` record, each
//! LEDC update is a `Duty` record on each of its wired pads, each RMT transmission its lines take
//! whole is a `Pulses` record on each of its wired pads, each Wi-Fi frame of a chip built with its
//! radio goes on the air, and its 480 MHz tick converts between picoseconds and its timeline.
//!
//! An LEDC update that moves its pad's drive moves it 1 ps after its record's end, a stop of its
//! own, so the record and the drive change never land together.
//!
//! Its samples are its wired ADC pads, GPIO1 to GPIO20, each against `GND`, in output order. A
//! conversion's start is a stop that asks for them, and the chip takes its pad's voltage there.
//!
//! A console packet has no line timing: every byte of one starts and ends at the cycle the
//! firmware flushed it.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use orbe_mcu::{self as mcu, Frame, I2cWatches, Mcu, Note, Phase, Place, Sent, SentKind, SpiPins};
use orbe_model::air::{Ack, AirFrame, Channel, Signal};
use orbe_model::{Cs, Drive, Lanes, Pulses, Quantity, Readings, Spi, SpiPhase, Stop, Time};

use super::gpio::Whole;
use super::i2c::Out as I2cOut;
use super::{
    Duty, Esp32s3, Fault, Halt, InFlight, Load, PadDrive, Refused, ResetCause, Tick, Touch, Train,
    Transfer, adc_pad,
};
use crate::host::{
    Drove, Program, crashed, driven, flash_refused, fold_crashes, pad_drive, pc, tick,
    tick_at_or_after, time, unsupported,
};

/// The supply pins, the GPIOs a board can wire, and the optional `CHIP_PU` chip-enable/reset pin.
/// GPIO22 to GPIO25 do not exist, and GPIO33 to GPIO37 belong to the in-package PSRAM.
pub const PINS: [&str; 43] = [
    "VCC", "GND", "GPIO0", "GPIO1", "GPIO2", "GPIO3", "GPIO4", "GPIO5", "GPIO6", "GPIO7", "GPIO8",
    "GPIO9", "GPIO10", "GPIO11", "GPIO12", "GPIO13", "GPIO14", "GPIO15", "GPIO16", "GPIO17",
    "GPIO18", "GPIO19", "GPIO20", "GPIO21", "GPIO26", "GPIO27", "GPIO28", "GPIO29", "GPIO30",
    "GPIO31", "GPIO32", "GPIO38", "GPIO39", "GPIO40", "GPIO41", "GPIO42", "GPIO43", "GPIO44",
    "GPIO45", "GPIO46", "GPIO47", "GPIO48", "CHIP_PU",
];

/// An ESP32-S3 and the GPIOs the host wired.
#[derive(Debug)]
pub struct Bridge {
    chip: Esp32s3,
    /// The GPIO of each output and watch.
    gpios: Vec<u8>,
    /// The GPIO of each sample.
    sampled: Vec<u8>,
    /// Host-to-chip USB Serial/JTAG console schedule, kept behind an `Arc` so future sends are
    /// re-queued each time the chip starts again.
    console: Arc<[(Time, Box<[u8]>)]>,
    image: Vec<Drive>,
    /// Whether each output pulls down, beside its drive in `image`.
    pulled_down: Vec<bool>,
    /// Whether each `Drive::PullUp` output uses the USB PHY's strong pull-up on GPIO20 instead of
    /// the pad's weak pull-up.
    strong_pull_up: Vec<bool>,
    /// The levels it last took, in watch order. Empty before the power-on input.
    levels: Vec<bool>,
    /// The watches the host added for each armed I2C bus, from this index on.
    i2c_watches: (usize, Vec<I2cWatches>),
    /// The outputs whose drive takes the armed I2C buses to their pads for good, one bit each.
    i2c_inputs: u64,
    /// Completed serial frames from before the chip last turned off that `deliver` has not
    /// drained yet.
    archived_frames: VecDeque<Frame>,
    /// Notes recorded before the chip last turned off.
    archived_notes: Vec<(Time, Note)>,
    /// The I2C records that a reset or a lost supply cut short, up to the stop that releases the
    /// pads.
    cut_i2c: Vec<Sent>,
    /// The fault that ended its run, once a stop reported it.
    fault: Option<(Time, Fault)>,
    /// A stop the chip reported whose time is past the last limit, which the first call
    /// through that time stops at.
    held: Option<(Time, Held)>,
    /// The latest time this copy has given the host: its last stop, or the limit of a call
    /// that met none.
    served: Option<Time>,
    /// Supply and `CHIP_PU` reset state driven by the host's watches.
    power: Power,
    /// What it draws from its supply, as [`Load::index`], from the last stop on.
    load: u8,
    /// The chip starts again and has not read the boot strap on GPIO0 yet. The first run after
    /// the start reads it, once the power-on pull-up has landed.
    strap_pending: bool,
    /// Its brown-out detector, set to reset the chip by itself, holds it off.
    browned: bool,
    /// When the flash ends the program or erase that `CHIP_PU` cut the chip off from.
    flash_free: Option<Time>,
    /// Its program had started before the chip last turned off.
    ran: bool,
    /// What its program drove up to some stop. What it drives now joins when it changes.
    drove: Drove,
    /// Outputs armed by [`Bridge::tell`] to send `[spi, pulses]` as records.
    armed: [u64; 2],
}

/// How long after its reset the chip counts as past its system start-up without a FreeRTOS tick
/// to say so, as a program with no FreeRTOS runs. A stock Arduino or ESP-IDF program starts its
/// tick about 9 ms after the reset.
const START_UP: u64 = 20_000_000_000;

impl Clone for Bridge {
    fn clone(&self) -> Self {
        Bridge {
            chip: self.chip.clone(),
            gpios: self.gpios.clone(),
            sampled: self.sampled.clone(),
            console: Arc::clone(&self.console),
            image: self.image.clone(),
            pulled_down: self.pulled_down.clone(),
            strong_pull_up: self.strong_pull_up.clone(),
            levels: self.levels.clone(),
            i2c_watches: self.i2c_watches.clone(),
            i2c_inputs: self.i2c_inputs,
            archived_frames: self.archived_frames.clone(),
            archived_notes: self.archived_notes.clone(),
            cut_i2c: self.cut_i2c.clone(),
            fault: self.fault,
            held: self.held,
            served: self.served,
            power: self.power,
            load: self.load,
            strap_pending: self.strap_pending,
            browned: self.browned,
            flash_free: self.flash_free,
            ran: self.ran,
            drove: self.drove,
            armed: self.armed,
        }
    }

    /// Keeps the cores' decode tables when they hold on `source`'s code, which spares a rewind
    /// to the committed copy decoding its code again.
    fn clone_from(&mut self, source: &Self) {
        let Bridge {
            chip,
            gpios,
            sampled,
            console,
            image,
            pulled_down,
            strong_pull_up,
            levels,
            i2c_watches,
            i2c_inputs,
            archived_frames,
            archived_notes,
            cut_i2c,
            fault,
            held,
            served,
            power,
            load,
            strap_pending,
            browned,
            flash_free,
            ran,
            drove,
            armed,
        } = self;
        chip.copy_from(&source.chip);
        gpios.clone_from(&source.gpios);
        sampled.clone_from(&source.sampled);
        if !Arc::ptr_eq(console, &source.console) {
            *console = Arc::clone(&source.console);
        }
        image.clone_from(&source.image);
        pulled_down.clone_from(&source.pulled_down);
        strong_pull_up.clone_from(&source.strong_pull_up);
        levels.clone_from(&source.levels);
        i2c_watches.clone_from(&source.i2c_watches);
        *i2c_inputs = source.i2c_inputs;
        archived_frames.clone_from(&source.archived_frames);
        archived_notes.clone_from(&source.archived_notes);
        cut_i2c.clone_from(&source.cut_i2c);
        *fault = source.fault;
        *held = source.held;
        *served = source.served;
        *power = source.power;
        *load = source.load;
        *strap_pending = source.strap_pending;
        *browned = source.browned;
        *flash_free = source.flash_free;
        *ran = source.ran;
        *drove = source.drove;
        *armed = source.armed;
    }
}

/// Supply and `CHIP_PU` reset state of the chip, driven by the host's watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    /// Before the first `input` at t = 0, or in a test with no supply watch.
    Init,
    /// Started unpowered at t = 0 and has never been powered yet.
    Waiting,
    /// Its supply is gone, or `CHIP_PU` is low. The chip is already the one that starts when both
    /// are back, and `origin` is where its tick 0 was before.
    Off { origin: Time },
    /// Powered and running, with chip tick 0 anchored at `origin`.
    On { origin: Time },
}

/// What a held stop does.
#[derive(Clone, Copy, Debug)]
enum Held {
    /// The drives the chip moved land, 1 ps after its `Moved` halt or at initial power-on.
    Moved,
    /// All pads release to off (no drive, no pulls) 1 ps after supply loss.
    PowerDown,
    /// The flash is done with what a `CHIP_PU` reset cut the chip off from, so the chip starts.
    Boot,
    /// A fault ends the run at this stop.
    Fault(Fault),
    /// What the chip draws from its supply changes with its supply state, 1 ps after the input
    /// that changed that state.
    Load,
}

/// The GPIOs among `gpios`, in their order, whose voltage the bridge samples: the ADC pads.
fn sampled(gpios: &[u8]) -> Vec<u8> {
    gpios
        .iter()
        .copied()
        .filter(|&gpio| adc_pad(gpio))
        .collect()
}

/// The pin of the part on `pad`.
fn pin(pad: u8) -> Option<&'static str> {
    PINS.into_iter()
        .find(|name| name.strip_prefix("GPIO") == Some(&pad.to_string()))
}

impl Bridge {
    /// `chip` at power-on, wired on `gpios` in output order, with each of `console`'s bytes
    /// sent to its console at the first tick at or after its time.
    pub fn new<'a>(
        mut chip: Esp32s3,
        gpios: Vec<u8>,
        console: impl IntoIterator<Item = (Time, &'a [u8])>,
    ) -> Bridge {
        let mut schedule = Vec::new();
        for (at, bytes) in console {
            chip.receive(tick_at_or_after(at), bytes);
            schedule.push((at, Box::<[u8]>::from(bytes)));
        }
        let mut bridge = Bridge {
            chip,
            sampled: sampled(&gpios),
            console: Arc::from(schedule),
            image: vec![Drive::Off; gpios.len()],
            pulled_down: vec![false; gpios.len()],
            strong_pull_up: vec![false; gpios.len()],
            gpios,
            levels: Vec::new(),
            i2c_watches: (usize::MAX, Vec::new()),
            i2c_inputs: 0,
            archived_frames: VecDeque::new(),
            archived_notes: Vec::new(),
            cut_i2c: Vec::new(),
            fault: None,
            held: None,
            served: None,
            power: Power::Init,
            load: 0,
            strap_pending: false,
            browned: false,
            flash_free: None,
            ran: false,
            drove: Drove::default(),
            armed: [0; 2],
        };
        bridge.refresh();
        bridge.redraw();
        bridge
    }

    /// Queues each console send after `origin`, the chip's power-on, at its time from there. A
    /// send before then reached an unpowered chip and is lost.
    fn queue_console(&mut self, origin: Time) {
        for (send_at, bytes) in self.console.iter() {
            if *send_at > origin {
                let rel = Time::from_ps(send_at.as_ps() - origin.as_ps());
                self.chip.receive(tick_at_or_after(rel), bytes);
            }
        }
    }

    fn origin(&self) -> Time {
        match self.power {
            Power::On { origin } | Power::Off { origin } => origin,
            Power::Init | Power::Waiting => Time::ZERO,
        }
    }

    fn to_tick(&self, at: Time) -> Tick {
        tick(Time::from_ps(
            at.as_ps().saturating_sub(self.origin().as_ps()),
        ))
    }

    fn tick_time(&self, t: Tick) -> Time {
        Time::from_ps(self.origin().as_ps().saturating_add(time(t).as_ps()))
    }

    /// What it draws in its supply state: the chip's row while it runs, and the power-off row
    /// without its supply and while `CHIP_PU` holds it in reset. ESP32-S3 Series Datasheet v2.2
    /// Table 5-10 measures the power-off row with `CHIP_PU` low.
    fn drawn(&self) -> Load {
        match self.power {
            Power::Init | Power::On { .. } => self.chip.load(),
            Power::Waiting | Power::Off { .. } => Load::Off,
        }
    }

    /// Takes what it draws at a stop.
    fn redraw(&mut self) {
        self.load = self.drawn().index();
    }

    /// A stop 1 ps after `at` for a supply state that changed what it draws, unless a stop
    /// there is already held.
    fn hold_load(&mut self, at: Time) {
        if self.chip.follows_load() && self.held.is_none() && self.drawn().index() != self.load {
            self.held = Some((Time::from_ps(at.as_ps() + 1), Held::Load));
        }
    }

    /// Gives the chip each of its GPIOs' `levels` that moved, from `now` on.
    fn take_changed(&mut self, now: Tick, levels: &[bool]) {
        let all = self.gpios.iter().zip(levels).enumerate();
        let changed = all.filter(|&(k, (_, level))| self.levels.get(k) != Some(level));
        (self.chip).input(now, changed.map(|(_, (&gpio, &level))| (gpio, level)));
    }

    /// Forgets the start that waits for the flash.
    fn drop_boot(&mut self) {
        self.held.take_if(|(_, held)| matches!(held, Held::Boot));
    }

    fn any_driven(&self) -> bool {
        self.image.iter().any(|&d| d != Drive::Off)
            || self.pulled_down.iter().any(|&p| p)
            || self.strong_pull_up.iter().any(|&s| s)
    }

    fn has_power_on_drive(&self) -> bool {
        self.gpios
            .iter()
            .any(|&gpio| self.chip.drive(gpio) != PadDrive::Off)
    }

    fn drives_differ_from_chip(&self) -> bool {
        self.image
            .iter()
            .zip(&self.pulled_down)
            .zip(&self.strong_pull_up)
            .zip(&self.gpios)
            .any(|(((&drive, &pd), &spu), &gpio)| {
                (drive, pd, spu) != pad_drive(self.chip.drive(gpio))
            })
    }

    fn clear_drives(&mut self) {
        self.image.fill(Drive::Off);
        self.pulled_down.fill(false);
        self.strong_pull_up.fill(false);
    }

    /// Drains frames completed at or before `through` from `self.chip`, converting ticks to
    /// absolute run times using the current `origin`.
    fn drain_chip_frames(&mut self, through: Tick, mut sent: impl FnMut(Frame)) {
        while let Some((at, byte)) = self.chip.take_sent(through) {
            let at = self.tick_time(at);
            sent(Frame {
                usart: 0,
                byte,
                start: at,
                end: at,
            });
        }
        while let Some(byte) = self.chip.take_uart(through) {
            // A start bit left queued moves a netted pad at a `Moved` halt, so the trace shows
            // that edge 1 ps after the tick. A start driven from an idle line changes the pad
            // on the tick. The row is that edge. A received copy shares it.
            let start = self.tick_time(byte.start);
            let start = if byte.start_moved {
                Time::from_ps(start.as_ps() + 1)
            } else {
                start
            };
            sent(Frame {
                usart: byte.port + 1,
                byte: byte.byte,
                start,
                end: self.tick_time(byte.end),
            });
        }
    }

    /// Collects notes from `self.chip` at or before `bound`, using the current `origin`. An access
    /// the program also made before the chip last turned off was noted then.
    fn collect_chip_notes(&self, bound: Time) -> Vec<(Time, Note)> {
        let unmodeled = self
            .chip
            .unmodeled()
            .filter(|(_, touch)| self.tick_time(touch.at) <= bound)
            .map(|(address, touch)| {
                let note = Note::UnmodeledRegister {
                    address,
                    register: Touch::register(address),
                    pc: pc(touch.pc),
                    write: touch.write,
                    kept: touch.kept,
                };
                (self.tick_time(touch.at), note)
            })
            .filter(|(_, note)| !self.archived_notes.iter().any(|(_, was)| was == note));
        let restart = self
            .chip
            .restart()
            .filter(|&(at, _)| self.tick_time(at) <= bound)
            .map(|(at, at_pc)| (self.tick_time(at), Note::Restart(pc(at_pc))));
        let crashes = self
            .chip
            .crashes()
            .iter()
            .map(|crash| (self.tick_time(crash.at), crashed(crash)))
            .filter(|&(at, _)| at <= bound);
        unmodeled.chain(restart).chain(crashes).collect()
    }

    /// Saves completed serial frames and notes up to `at` before `self.chip` turns off.
    fn archive_before_reset(&mut self, at: Time) {
        let mut drained = Vec::new();
        let through = self.to_tick(at);
        self.drain_chip_frames(through, |frame| drained.push(frame));
        drained.sort_by_key(|frame| frame.end);
        self.archived_frames.extend(drained);
        let notes = self.collect_chip_notes(at);
        self.archived_notes.extend(notes);
    }

    /// Ends the I2C transfers of records under way as the chip goes off at `at`, where the pads
    /// let go 1 ps later.
    fn cut_i2c(&mut self, at: Time) {
        let end = Time::from_ps(at.as_ps() + 1);
        let (now, origin) = (self.to_tick(at), self.origin());
        let after = end.as_ps() - self.tick_time(now).as_ps();
        for (port, scl, sda, mut out) in self.chip.cut_i2c(now, after) {
            for op in &mut out.ops {
                if let mcu::I2cOp::Cut {
                    fell: Some(fell), ..
                } = op
                {
                    *fell = Time::from_ps(origin.as_ps() + fell.as_ps());
                }
            }
            let sent = self.i2c(port, [scl, sda], out);
            self.cut_i2c.push(Sent {
                start: end,
                end,
                ..sent
            });
        }
    }

    /// The held stop, once `limit` reaches it. A fault ends the run there, moved drives land
    /// there, and a power-down releases every pad there.
    fn take_held(&mut self, limit: Time) -> Option<Stop> {
        let (at, held) = self.held.take_if(|&mut (at, _)| at <= limit)?;
        self.served = Some(at);
        match held {
            Held::Moved => self.refresh(),
            Held::PowerDown => self.clear_drives(),
            Held::Boot => {
                self.boot(at, &self.levels.clone());
                self.refresh();
            }
            Held::Fault(fault) => self.fault = Some((at, fault)),
            Held::Load => {}
        }
        self.redraw();
        Some(Stop {
            at,
            sample: false,
            record: !self.cut_i2c.is_empty(),
        })
    }

    /// Starts the chip after it was off, with its tick 0 at `at` and its GPIOs at `levels`, in
    /// watch order.
    fn boot(&mut self, at: Time, levels: &[bool]) {
        self.queue_console(at);
        self.rebase_i2c_moves(at);
        self.power = Power::On { origin: at };
        self.strap_pending = self.output(0).is_some();
        let all = self.gpios.iter().copied().zip(levels.iter().copied());
        self.chip.input(Tick(0), all);
    }

    /// As the chip starts again, reads the boot strap on GPIO0 before it runs, by then with its
    /// power-on weak pull-up applied. GPIO0 low selects the ROM's joint download boot
    /// (ESP32-S3 Series Datasheet v2.2 Table 3-1 and Table 3-3), which the model does not run, so
    /// the run ends there, 1 ps after the last time served.
    fn read_strap(&mut self, limit: Time) -> Option<Stop> {
        if !std::mem::take(&mut self.strap_pending) {
            return None;
        }
        let k = self.output(0)?;
        if self.levels.get(k).copied().unwrap_or(true) {
            return None;
        }
        let served = self.served.unwrap_or(Time::ZERO);
        let fault = Fault::Refused(
            Refused::Register("CHIP_PU", "download_boot"),
            self.chip.pro_pc(),
        );
        self.held = Some((Time::from_ps(served.as_ps() + 1), Held::Fault(fault)));
        self.take_held(limit)
    }

    /// The next stop at or before `limit`, if any. [`Mcu::run_until`] marks `limit` served when
    /// there is none.
    fn next_stop(&mut self, limit: Time) -> Option<Stop> {
        if self.held.is_some() {
            return self.take_held(limit);
        }
        if self.fault.is_some() {
            return None;
        }
        if let Some(stop) = self.read_strap(limit) {
            return Some(stop);
        }
        match self.power {
            Power::Waiting | Power::Off { .. } => return None,
            Power::On { origin } if limit < origin => return None,
            Power::Init | Power::On { .. } => {}
        }
        let halt = self.chip.run_until(self.to_tick(limit))?;
        let at = self.tick_time(halt.at());
        let (at, record, sample) = match halt {
            Halt::Change {
                image,
                record,
                sample,
                ..
            } => {
                if image {
                    self.served = Some(at);
                    self.refresh();
                }
                (at, record, sample)
            }
            Halt::Moved(_) => {
                self.held = Some((Time::from_ps(at.as_ps() + 1), Held::Moved));
                return self.take_held(limit);
            }
            Halt::Down(_) => {
                self.go_down(at);
                return self.take_held(limit);
            }
            Halt::Fault(_, fault) => {
                // A Moved landing of this tick is already 1 ps later, and the input there can
                // refuse a pulse. The refusal stays on the tick, so its stop is the next
                // picosecond after whatever this copy has already given the host.
                let at = match self.served {
                    Some(served) if at <= served => Time::from_ps(served.as_ps() + 1),
                    _ => at,
                };
                self.held = Some((at, Held::Fault(fault)));
                return self.take_held(limit);
            }
        };
        self.redraw();
        self.served = Some(at);
        Some(Stop { at, sample, record })
    }

    /// The output on `pad`, when the host wired it.
    fn output(&self, pad: u8) -> Option<usize> {
        self.gpios.iter().position(|&gpio| gpio == pad)
    }

    /// Has what SPI and RMT send go whole to the outputs in `takes`, and by its edges to any other.
    pub fn tell(&mut self, takes: Whole) {
        self.armed = [takes.only | takes.clock, takes.pulses];
        let pads = |takes: u64| {
            let others = self.gpios.iter().enumerate();
            let others = others.filter(|(output, _)| takes >> output & 1 == 0);
            others.fold(u64::MAX, |pads, (_, gpio)| pads & !(1 << gpio))
        };
        self.chip.soc.gpio.whole = Whole {
            cs: pads(takes.cs),
            clock: pads(takes.clock),
            data: pads(takes.data),
            miso: pads(takes.miso),
            pulses: pads(takes.pulses),
            only: !pads(!takes.only),
        };
    }

    /// The outputs [`Bridge::tell`] armed to send `[spi clocks, RMT pulses]` as records.
    pub fn armed(&self) -> [u64; 2] {
        self.armed
    }

    /// Whether SPI2 or SPI3 is currently routed to an armed SPI clock output.
    pub fn runs_spi_records(&self) -> bool {
        super::spi2::CLOCKS.iter().any(|&signal| {
            self.chip
                .soc
                .gpio
                .routed(signal)
                .and_then(|pad| self.output(pad))
                .is_some_and(|out| self.armed[0] >> out & 1 != 0)
        })
    }

    /// Arms the I2C buses on `buses`, each the outputs of a pair of `SCL` and `SDA` pads, to run
    /// as records, held to `hold`, as [`Esp32s3::hold_i2c`] says, with the watches of each in
    /// `watches`, from index `first` on. In each of `moves`, around a move of a switch that may
    /// change a supply, and from the first drive of an output of `inputs` on, they run on their pads.
    pub fn hold_i2c(
        &mut self,
        buses: &[(usize, usize)],
        hold: mcu::I2cHold,
        first: usize,
        watches: Vec<I2cWatches>,
        moves: &[Range<Time>],
        inputs: &[usize],
    ) {
        self.i2c_inputs = inputs.iter().fold(0, |bits, &output| bits | 1 << output);
        let pads = buses
            .iter()
            .map(|&(scl, sda)| (self.gpios[scl], self.gpios[sda]))
            .collect();
        self.chip.hold_i2c(pads, hold);
        let ticks = |moves: &Range<Time>| self.to_tick(moves.start)..self.to_tick(moves.end);
        let moves = moves.iter().map(ticks).collect();
        let armed = self.chip.soc.i2c_armed.as_mut();
        armed.expect("armed just now").moves = moves;
        self.i2c_watches = (first, watches);
    }

    /// Keeps the armed buses on their pads through `window` too, around a move a person makes.
    pub fn i2c_supply_moves(&mut self, window: &Range<Time>) {
        let window = self.to_tick(window.start)..self.to_tick(window.end);
        if let Some(armed) = self.chip.soc.i2c_armed.as_mut() {
            armed.moves.retain(|other| other.end > window.start);
            armed.moves.push(window);
        }
    }

    /// Counts the armed buses' windows from the chip's new tick 0 at `at`.
    fn rebase_i2c_moves(&mut self, at: Time) {
        let Tick(since) = self.to_tick(at);
        if let Some(armed) = self.chip.soc.i2c_armed.as_mut() {
            for window in &mut armed.moves {
                let from = |t: Tick| Tick(t.0.saturating_sub(since));
                *window = from(window.start)..from(window.end);
            }
        }
    }

    /// The `SCL` and `SDA` outputs of each bus [`Bridge::hold_i2c`] armed.
    pub fn i2c_armed(&self) -> Vec<(usize, usize)> {
        self.outputs_of(self.chip.i2c_armed())
    }

    /// The `SCL` and `SDA` outputs of each armed bus an I2C port drives now, so it runs as
    /// records. The other armed pairs are plain pads now and move as ever.
    pub fn i2c_driven(&self) -> Vec<(usize, usize)> {
        self.outputs_of(&self.chip.i2c_driven())
    }

    fn outputs_of(&self, pads: &[(u8, u8)]) -> Vec<(usize, usize)> {
        let output = |gpio: u8| self.gpios.iter().position(|&g| g == gpio);
        (pads.iter())
            .filter_map(|&(scl, sda)| Some((output(scl)?, output(sda)?)))
            .collect()
    }

    /// `train` as its `Pulses` record, named by its pad's pin.
    fn pulses(&self, train: Train) -> Sent {
        Sent {
            start: self.tick_time(train.start),
            end: self.tick_time(train.end),
            peripheral: "RMT",
            pin: pin(train.pad).expect("a pad with a net has a pin"),
            kind: SentKind::Pulses {
                pulses: Pulses {
                    idle: train.idle,
                    pulses: std::sync::Arc::from(train.pulses),
                },
                output: self.output(train.pad).expect("a train's pad has a net"),
            },
        }
    }

    /// The copy stands at `at`, and no live or unreported RMT transmission or SPI transfer
    /// covers `at`. A copy that ran past `at` is not the state at the cut.
    fn nothing_through(&self, at: Time) -> bool {
        self.served == Some(at) && !self.chip.transmission_open(self.to_tick(at))
    }

    /// Runs this copy to the cut at `at`, where every stop by `at` has landed, so it meets none.
    /// The chip then runs through the rest of `at`'s tick, where only a halt whose stop falls
    /// after `at` is left: drives moved on the tick land 1 ps after it, and a fault behind them
    /// lands after the last time served, which is `at`.
    fn reach_cut(&mut self, at: Time) {
        assert!(
            self.run_until(at).is_none(),
            "a cut meets no stop at or before {at:?}"
        );
        while let Some(halt) = self.chip.run_until(self.to_tick(at)) {
            let after = match halt {
                Halt::Change { .. } => false,
                Halt::Moved(tick) => self.tick_time(tick) == at,
                Halt::Down(_) | Halt::Fault(..) => true,
            };
            assert!(after, "a cut at {at:?} meets {halt:?}, a stop by then");
        }
    }

    /// What it was still sending at `at`: the part of an RMT transmission, one record per wired
    /// pad, then each SPI transfer whole. Each pulse record ends one picosecond after `at`, so a
    /// chain cut at `at` takes the pairs read by then. An SPI record keeps its own end, since
    /// its target takes none of it, and is sent only for the engine to check its lines.
    fn flying(&self, at: Time) -> Vec<Sent> {
        let mut copy = self.clone();
        copy.reach_cut(at);
        let InFlight { train, transfers } = copy.chip.in_flight(self.to_tick(at));
        let end = Time::from_ps(at.as_ps().saturating_add(1));
        let mut sent = Vec::new();
        if let Some(flight) = train {
            let pulses: std::sync::Arc<[(bool, u64)]> = std::sync::Arc::from(flight.pulses);
            sent.extend(flight.pads.into_iter().filter_map(|pad| {
                Some(Sent {
                    start: self.tick_time(flight.start),
                    end,
                    peripheral: "RMT",
                    pin: pin(pad)?,
                    kind: SentKind::Pulses {
                        pulses: Pulses {
                            idle: flight.idle,
                            pulses: pulses.clone(),
                        },
                        output: self.output(pad)?,
                    },
                })
            }));
        }
        sent.extend(transfers.into_iter().map(|transfer| self.spi(transfer)));
        sent
    }

    /// `duty` as its `Duty` record, named by its pad's pin.
    fn duty(&self, duty: Duty) -> Sent {
        let at = self.tick_time(duty.at);
        Sent {
            start: at,
            end: at,
            peripheral: "LEDC",
            pin: pin(duty.pad).expect("a pad with a net has a pin"),
            kind: SentKind::Duty {
                duty: duty.duty,
                output: self.output(duty.pad).expect("a duty's pad has a net"),
            },
        }
    }

    /// `transfer` as its `Spi` record, named by the pin of its CS pad, or its host (`SPI2` or
    /// `SPI3`) when no pin of the part carries CS. A signal whose pad has no net is on no output.
    fn spi(&self, transfer: Transfer) -> Sent {
        let lanes = |count: u8| match count {
            1 => Lanes::One,
            2 => Lanes::Two,
            4 => Lanes::Four,
            _ => unreachable!("SPI2 and SPI3 send on 1, 2 or 4 lanes"),
        };
        let output = |pad: Option<u8>| pad.and_then(|pad| self.output(pad));
        let pads = transfer.pads;
        Sent {
            start: self.tick_time(transfer.first),
            end: self.tick_time(transfer.end),
            peripheral: transfer.peripheral,
            pin: pads.cs.and_then(pin).unwrap_or(transfer.peripheral),
            kind: SentKind::Spi {
                spi: Spi {
                    phases: transfer
                        .phases
                        .iter()
                        .map(|phase| SpiPhase {
                            bits: phase.bits,
                            lanes: lanes(phase.lanes),
                            value: phase.value,
                        })
                        .collect(),
                    lanes: lanes(transfer.lanes),
                    data: transfer.data.into(),
                    clock_hz: transfer.clock_hz,
                    cs: if transfer.held {
                        Cs::Held
                    } else {
                        Cs::Released
                    },
                    miso: transfer.miso,
                },
                pins: SpiPins {
                    cs: output(pads.cs),
                    sclk: output(pads.sclk),
                    data: pads.data.map(output),
                },
                bang: None,
            },
        }
    }

    /// `out` of the I2C port `port` as its `I2c` record, named by its `SCL` pad's pin.
    fn i2c(&self, port: usize, pads: [Option<u8>; 2], out: I2cOut) -> Sent {
        // A port runs as records only on a pair of pads the host armed, each an output.
        let [scl, sda] = pads.map(|pad| {
            pad.and_then(|pad| self.output(pad))
                .expect("an armed I2C pad is an output")
        });
        let at = self.tick_time(out.end);
        let edges = out.edges.iter().map(|edge| mcu::I2cEdge {
            at: Time::from_ps(self.tick_time(edge.at).as_ps() + edge.after_ps),
            scl: edge.scl,
            high: edge.high,
        });
        let name = super::i2c::NAMES[port];
        Sent {
            start: at,
            end: at,
            peripheral: name,
            pin: pin(self.gpios[scl]).unwrap_or(name),
            kind: SentKind::I2c {
                i2c: mcu::I2cSent {
                    edges: edges.collect(),
                    ops: out.ops,
                },
                scl,
                sda,
            },
        }
    }

    fn refresh(&mut self) {
        // Once `served` is at the change, and before the new drives land.
        self.drove = self.drove_by_now();
        let outputs = self
            .image
            .iter_mut()
            .zip(&mut self.pulled_down)
            .zip(&mut self.strong_pull_up);
        for (((drive, pulled_down), strong_pull_up), &gpio) in outputs.zip(&self.gpios) {
            (*drive, *pulled_down, *strong_pull_up) = pad_drive(self.chip.drive(gpio));
        }
        if driven(&self.image) & self.i2c_inputs != 0
            && let Some(armed) = self.chip.soc.i2c_armed.as_mut()
        {
            armed.moves = vec![Tick(0)..Tick(u64::MAX)];
        }
    }

    /// What its program drove up to now.
    fn drove_by_now(&self) -> Drove {
        self.drove.by_now(&self.image, self.program())
    }

    fn program(&self) -> Program {
        let booted = self.chip.booted();
        let since = time(booted)
            .as_ps()
            .saturating_sub(time(self.drove.boot).as_ps());
        Program {
            booted,
            ran: since >= START_UP,
            runs: self.runs(),
        }
    }

    /// Turns the chip off at `at`, as its supply goes or `CHIP_PU` goes low: it keeps what the
    /// host has yet to take, forgets all but its flash, and lets go of its pads 1 ps later.
    fn turn_off(&mut self, at: Time) {
        self.ran = self.started();
        self.drove = Drove {
            since_reset: 0,
            ..self.drove_by_now()
        };
        self.archive_before_reset(at);
        self.cut_i2c(at);
        let busy = self.chip.flash_busy_until(self.to_tick(at));
        self.flash_free = busy.map(|until| self.tick_time(until));
        self.reset(at);
        self.drove.boot = self.chip.booted();
        self.fault = None;
        self.strap_pending = false;
    }

    /// The chip's digital core goes down at `at`, its tick 0 from there on, for a deep sleep or a
    /// reset, as [`Bridge::turn_off`] has it. 1 ps later the pads do what they do from there.
    fn go_down(&mut self, at: Time) {
        self.ran = self.started();
        self.drove = Drove {
            since_reset: 0,
            boot: Tick(0),
            ..self.drove_by_now()
        };
        self.archive_before_reset(at);
        self.cut_i2c(at);
        self.chip.go_down();
        self.queue_console(at);
        self.rebase_i2c_moves(at);
        // A `Moved` halt on `at` already landed 1 ps later, so keep `served` monotonic and land
        // the power-down 1 ps after whatever this copy has already given the host.
        let floor = self.served.map_or(at, |served| served.max(at));
        self.power = Power::On { origin: at };
        self.served = Some(floor);
        self.held = Some((Time::from_ps(floor.as_ps() + 1), Held::Moved));
    }

    /// Puts the chip back to the one that starts at a power-on, off from `at` on.
    fn reset(&mut self, at: Time) {
        let origin = self.origin();
        self.chip.reset_chip_pu();
        self.power = Power::Off { origin };
        self.let_go(at);
    }

    /// Has the pads let go 1 ps after `at`, where one drives or an I2C record was cut.
    fn let_go(&mut self, at: Time) {
        self.held = (self.any_driven() || !self.cut_i2c.is_empty())
            .then_some((Time::from_ps(at.as_ps() + 1), Held::PowerDown));
    }

    /// Whether its program runs, past the system start-up after the last reset, as
    /// [`Mcu::started`] says for the whole run.
    fn runs(&self) -> bool {
        let up = self.served.is_some_and(|at| {
            let booted = self.tick_time(self.chip.booted());
            at.as_ps().saturating_sub(booted.as_ps()) >= START_UP
        });
        matches!(self.power, Power::On { .. })
            && !self.chip.sleeps_deep()
            && (up || self.chip.os_ticks())
    }
}

impl Mcu for Bridge {
    const USARTS: &'static [&'static str] = &["USB_SERIAL_JTAG", "UART0", "UART1", "UART2"];
    const SENDS: bool = true;
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];

    /// Leaves out the code's id and a latest peripheral tick that no later access reads, as
    /// `Esp32s3::take_bookkeeping` says.
    fn same_run(&self, other: &Self) -> bool {
        let mut other = other.clone();
        other.chip.take_bookkeeping(&self.chip);
        mcu::digest(self) == mcu::digest(&other)
    }

    #[inline]
    fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let stop = self.next_stop(limit);
        if stop.is_none() {
            self.served = Some(limit);
        }
        stop
    }

    #[inline]
    fn drive(&self) -> &[Drive] {
        &self.image
    }

    #[inline]
    fn pulled_down(&self) -> &[bool] {
        &self.pulled_down
    }

    #[inline]
    fn strong_pull_up(&self) -> &[bool] {
        &self.strong_pull_up
    }

    /// The row of the datasheet's current tables it draws, as [`Load::index`].
    #[inline]
    fn load(&self) -> u8 {
        self.load
    }

    /// Once FreeRTOS runs its tick, which starts just before `setup()` or `app_main`.
    fn started(&self) -> bool {
        let up = match self.power {
            Power::On { origin } => self
                .served
                .is_some_and(|at| at.as_ps().saturating_sub(origin.as_ps()) >= START_UP),
            Power::Init => false,
            _ => return self.ran,
        };
        self.ran || up || self.chip.os_ticks()
    }

    fn asleep_no_wake(&self) -> Option<mcu::AsleepNoWake> {
        if !matches!(self.power, Power::Init | Power::On { .. })
            || self.fault.is_some()
            || !self.started()
        {
            return None;
        }
        let (entered, deep) = self.chip.asleep_no_wake()?;
        let at = self.tick_time(entered);
        self.served
            .is_none_or(|served| at <= served)
            .then_some(mcu::AsleepNoWake { at, deep })
    }

    fn drove(&self, output: usize) -> bool {
        self.drove_by_now().run >> output & 1 == 1
    }

    fn drove_since_reset(&self, output: usize) -> bool {
        self.drove.since_reset(output, &self.image, self.program())
    }

    fn i2c_buses(&self) -> [Option<[usize; 2]>; 2] {
        self.chip
            .i2c_buses()
            .map(|p| p.and_then(|(c, d)| Some([self.output(c)?, self.output(d)?])))
    }

    fn sampling(&self) -> u32 {
        self.chip
            .sampling()
            .filter_map(|pad| self.sampled.iter().position(|&gpio| gpio == pad))
            .fold(0, |mask, k| mask | 1 << k)
    }

    /// Its ADC pads' voltages, in `sampled` order, and the scene's ambient temperature.
    fn sample(&mut self, _at: Time, volts: &[f64], world: &Readings) {
        let sampled = &self.sampled;
        self.chip.sample(|gpio| {
            let k = sampled.iter().position(|&pad| pad == gpio);
            volts[k.expect("a conversion's pad has a net")]
        });
        let temp_c = world
            .get(Quantity::Temperature)
            .unwrap_or(Quantity::Temperature.row().default);
        self.chip.sample_temperature(temp_c);
    }

    /// Its GPIOs' levels, in watch order, followed by the optional supply watch (high once
    /// `VCC - GND` reaches [`OPERATING_SUPPLY_MIN_V`](super::OPERATING_SUPPLY_MIN_V), low at or
    /// below [`MIN_SUPPLY_V`](super::MIN_SUPPLY_V)), the brown-out detector's (low at or below
    /// [`BROWN_OUT_V`](super::BROWN_OUT_V)) and the optional `CHIP_PU` watch (high above
    /// `0.75 * VDD`, low below `0.25 * VDD`), then the [`I2cWatches`].
    fn input(&mut self, at: Time, levels: &[bool]) {
        let own = levels.len().min(self.i2c_watches.0);
        debug_assert!(
            own >= self.gpios.len() && own <= self.gpios.len() + 3,
            "expected one watch per GPIO plus optional supply, brown-out and CHIP_PU watches"
        );
        let own = &levels[..own];
        let power = |k: usize| own.get(self.gpios.len() + k).copied().unwrap_or(true);
        let (supplied, over, chip_pu) = (power(0), power(1), power(2));
        // A detector that resets the chip by itself holds it off, as a lost supply does.
        self.browned = !over && (self.browned || self.chip.brown_out_resets());
        let powered = supplied && !self.browned;
        let gpio_levels = &levels[..self.gpios.len()];
        let on = powered && chip_pu;
        match self.power {
            Power::Init if on => {
                self.power = Power::On { origin: Time::ZERO };
                self.take_changed(Tick(0), gpio_levels);
            }
            Power::Init if !powered => {
                self.power = Power::Waiting;
                self.let_go(at);
            }
            Power::Waiting if !powered => {}
            Power::Waiting if on => {
                let has_drive = self.has_power_on_drive();
                self.chip.clear_console();
                self.boot(at, gpio_levels);
                // Its state is a sketch's at its first line, past the strap.
                self.strap_pending = false;
                self.held = has_drive.then_some((Time::from_ps(at.as_ps() + 1), Held::Moved));
            }
            Power::Init | Power::Waiting => self.reset(at),
            Power::On { .. } if on => self.take_changed(self.to_tick(at), gpio_levels),
            Power::On { .. } => self.turn_off(at),
            Power::Off { .. } if !on => self.drop_boot(),
            Power::Off { .. } => {
                // The flash has no reset pin and answers nothing until it is done, so the ROM
                // finds no program before then.
                if let Some(free) = self.flash_free.filter(|&free| free > at) {
                    self.held = Some((free, Held::Boot));
                } else {
                    let has_drive = self.drives_differ_from_chip();
                    self.boot(at, gpio_levels);
                    self.held = has_drive.then_some((Time::from_ps(at.as_ps() + 1), Held::Moved));
                }
            }
        }
        if !powered {
            // The flash loses its supply too, and what it was in the middle of.
            self.flash_free = None;
        }
        if matches!(self.power, Power::On { .. }) {
            self.chip.supply(!over);
        }
        self.hold_load(at);
        for (k, watches) in self.i2c_watches.1.iter().enumerate() {
            let pads = self.chip.i2c_armed()[k];
            (self.chip).feed_i2c(pads, watches.fed.is_none_or(|watch| levels[watch]));
            if self.levels.is_empty() || !matches!(self.power, Power::On { .. }) {
                continue;
            }
            for address in watches.lost(&self.levels, levels) {
                (self.chip).lose_i2c_target(self.to_tick(at), pads, address);
            }
        }
        self.levels = levels.to_vec();
    }

    /// Takes the console bytes whose packet went on a tick at or before `through`'s last.
    fn deliver(&mut self, through: Time, mut sent: impl FnMut(Frame), _saw: impl FnMut(Phase)) {
        while let Some(frame) = self
            .archived_frames
            .front()
            .filter(|frame| frame.end <= through)
            .copied()
        {
            self.archived_frames.pop_front();
            sent(frame);
        }
        let through = match self.power {
            Power::On { origin } if origin <= through => self.to_tick(through),
            _ => return,
        };
        self.drain_chip_frames(through, sent);
    }

    /// The SPI2 transfers, then the LEDC updates, then the RMT transmissions.
    fn take_sent(&mut self, mut sent: impl FnMut(Sent)) {
        let transfers: Vec<Transfer> = self.chip.take_transfers().collect();
        for transfer in transfers {
            sent(self.spi(transfer));
        }
        for (port, scl, sda, out) in self.chip.take_i2c() {
            sent(self.i2c(port, [scl, sda], out));
        }
        let served = self.served.unwrap_or(Time::ZERO);
        let cut = self.cut_i2c.extract_if(.., |cut| cut.end <= served);
        cut.for_each(&mut sent);
        let duties: Vec<Duty> = self.chip.take_duties().collect();
        for duty in duties {
            sent(self.duty(duty));
        }
        let trains: Vec<Train> = self.chip.take_trains().collect();
        for train in trains {
            sent(self.pulses(train));
        }
    }

    /// SPI2's read, into `SPI_W0` on.
    fn answered(&mut self, _at: Time, miso: &[u8]) {
        // Not to a chip that went off as the record ended.
        if matches!(self.power, Power::Init | Power::On { .. }) {
            self.chip.answered(miso);
        }
    }

    /// A chip built with its Wi-Fi radio is a station on the air.
    fn radio(&self) -> bool {
        self.chip.has_radio()
    }

    /// The channel its RF PLL last started on, while it has power.
    fn tuned(&self) -> Option<Channel> {
        if !matches!(self.power, Power::Init | Power::On { .. }) {
            return None;
        }
        self.chip.tuned().and_then(Channel::new)
    }

    fn linked(&self) -> bool {
        matches!(self.power, Power::Init | Power::On { .. }) && self.chip.linked()
    }

    fn take_aired(&mut self, mut aired: impl FnMut(AirFrame)) {
        if let Some(frame) = self.chip.take_aired() {
            aired(AirFrame {
                start: self.tick_time(frame.start),
                end: self.tick_time(frame.end),
                channel: Channel::new(frame.channel).expect("a tuned channel"),
                rate: frame.rate,
                mpdu: frame.mpdu,
            });
        }
    }

    /// The MAC takes a frame its filters pass into its receive list, and acknowledges one to
    /// the station.
    fn hear(&mut self, at: Time, frame: &AirFrame, signal: Signal) -> Ack {
        if !matches!(self.power, Power::Init | Power::On { .. }) {
            return Ack::None;
        }
        let start = self.to_tick(frame.start);
        let at = self.to_tick(at);
        let acked = self.chip.hear(
            start,
            at,
            &frame.mpdu,
            frame.rate,
            signal.rssi_dbm,
            signal.noise_dbm,
        );
        if acked { Ack::Acked } else { Ack::None }
    }

    fn acked(&mut self, _at: Time, ack: Ack) {
        self.chip.acked(ack);
    }

    fn in_flight(&self, ahead: &Self, at: Time) -> Vec<Sent> {
        if !matches!(self.power, Power::Init | Power::On { .. })
            || !matches!(ahead.power, Power::Init | Power::On { .. })
            || ahead.nothing_through(at)
        {
            return Vec::new();
        }
        self.flying(at)
    }

    fn fault(&self) -> Option<(Time, mcu::Fault)> {
        let (at, fault) = self.fault?;
        let fault = match fault {
            Fault::Unsupported(core, unimplemented) => unsupported(core, &unimplemented),
            Fault::UnmappedFetch(p) => mcu::Fault::UnmappedFetch(pc(p)),
            Fault::Halted(p) => mcu::Fault::Halted(pc(p)),
            Fault::Setting(peripheral, setting, p) => mcu::Fault::UnsupportedSetting {
                peripheral,
                setting: mcu::Setting::Transfer(setting.name()),
                pc: pc(p),
            },
            Fault::Refused(refused, p) => {
                let (peripheral, setting) = match refused {
                    Refused::Interrupt(peripheral) => (peripheral, mcu::Setting::Interrupt),
                    Refused::Register(peripheral, setting) => {
                        (peripheral, mcu::Setting::Register(setting))
                    }
                    Refused::Unsimulated(block, what) => (block, mcu::Setting::Unsimulated(what)),
                };
                mcu::Fault::UnsupportedSetting {
                    peripheral,
                    setting,
                    pc: pc(p),
                }
            }
            Fault::Watchdog {
                watchdog,
                stage,
                reset,
            } => mcu::Fault::Watchdog {
                watchdog: watchdog.name(),
                stage,
                reset: reset.name(),
            },
            Fault::EfuseProgram(p) => mcu::Fault::EfuseProgram(pc(p)),
            Fault::FlashCommand(refusal, p) => flash_refused(refusal, p),
            Fault::FlashPin(pad, p) => mcu::Fault::FlashPin {
                pin: pin(pad).expect("a flash pad is a pin"),
                pc: pc(p),
            },
            Fault::FaultRestart(cause, p) => mcu::Fault::FaultRestart {
                reason: match cause {
                    ResetCause::Panic => mcu::ResetReason::Panic,
                    ResetCause::InterruptWatchdog => mcu::ResetReason::InterruptWatchdog,
                    ResetCause::TaskWatchdog => mcu::ResetReason::TaskWatchdog,
                    ResetCause::Watchdog => mcu::ResetReason::Watchdog,
                    ResetCause::Brownout => mcu::ResetReason::Brownout,
                    ResetCause::Unreadable => mcu::ResetReason::Unreadable,
                },
                pc: pc(p),
            },
            Fault::UnmappedLoad { address, pc: p } => {
                mcu::Fault::UnmappedLoad { address, pc: pc(p) }
            }
            Fault::PsramPastEnd {
                address,
                write,
                pc: p,
            } => mcu::Fault::PsramPastEnd {
                address,
                write,
                pc: pc(p),
            },
            Fault::Clock(p) => mcu::Fault::UnsupportedClock(pc(p)),
        };
        Some((at, fault))
    }

    fn read(&self, output: usize) -> Option<Time> {
        if !matches!(self.power, Power::On { .. }) {
            return None;
        }
        let gpio = *self.gpios.get(output)?;
        self.chip.pin_read_at(gpio).map(|tick| self.tick_time(tick))
    }

    fn places(&self, mut saw: impl FnMut(Place)) {
        if !matches!(self.power, Power::On { .. }) {
            return;
        }
        let runs = self.runs();
        self.chip.places(|place| match runs {
            true => saw(place),
            false => saw(Place::starting_up(place.cpu)),
        });
    }

    /// Each unmodeled register first touched at or before `through`, then the restart, when
    /// the firmware reset the chip by then, and each kind of crash by then, at its first.
    fn notes(&self, through: Time) -> Vec<(Time, Note)> {
        let mut out: Vec<(Time, Note)> = self
            .archived_notes
            .iter()
            .filter(|&&(at, _)| at <= through)
            .cloned()
            .collect();
        if matches!(self.power, Power::On { .. }) {
            out.extend(self.collect_chip_notes(through));
        }
        fold_crashes(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::s3::TICK_HZ;

    /// A console byte reaches the chip at the first tick at or after its time, never before.
    #[test]
    fn a_send_lands_on_the_first_tick_at_or_after_its_time() {
        assert_eq!(tick_at_or_after(Time::from_ps(75_000)), Tick(36));
        assert_eq!(tick_at_or_after(Time::from_ps(75_001)), Tick(37));
        assert_eq!(tick_at_or_after(Time::from_ps(1)), Tick(1));
        for ps in [1u64, 2083, 2084, 1_500_000_001] {
            let Tick(at) = tick_at_or_after(Time::from_ps(ps));
            let scaled = u128::from(ps) * u128::from(TICK_HZ);
            assert!(u128::from(at) * 1_000_000_000_000 >= scaled, "{ps}");
            assert!(u128::from(at - 1) * 1_000_000_000_000 < scaled, "{ps}");
        }
    }

    /// A chip on GPIO9 as SDA and GPIO10 as SCL that starts writing `0xA5` at 400 kHz with the
    /// filter at 7 cycles, then spins.
    fn i2c_bridge() -> Bridge {
        const I2C0: u32 = 0x6001_3000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let mut stores = vec![(0x600c_0018, 0xf9c1_e06f | 1 << 7)];
        for (pad, signal) in [(9u32, 90u32), (10, 89)] {
            stores.extend([
                (IO_MUX + 0x4 + 4 * pad, 1 << 12 | 1 << 9 | 1 << 8),
                (GPIO + 0x74 + 4 * pad, 1 << 2),
                (GPIO + 0x554 + 4 * pad, signal),
                (GPIO + 0x154 + 4 * signal, 1 << 7 | pad),
            ]);
        }
        let mode = 1 | 1 << 1 | 1 << 4;
        stores.extend(
            [
                (0x00, 49),
                (0x30, 11),
                (0x34, 24),
                (0x38, 23 << 9 | 27),
                (0x40, 49),
                (0x44, 49),
                (0x48, 49),
                (0x4c, 49),
                (0x0c, 10 | 1 << 5),
                (0x54, 1 << 21),
                (0x50, 7 | 7 << 4 | 1 << 8 | 1 << 9),
                (0x04, mode | 1 << 11),
                (0x1c, 0xa5),
                (0x58, 6 << 11),
                (0x5c, 1 << 11 | 1 << 8 | 1),
                (0x60, 2 << 11),
                (0x04, mode | 1 << 11 | 1 << 5),
            ]
            .map(|(offset, value)| (I2C0 + offset, value)),
        );
        bridge(&[9, 10], &stores)
    }

    /// A bridge on `gpios` that runs `stores`, each an `l32r` of its address and value and an
    /// `s32i`, then spins.
    fn bridge(gpios: &[u8], stores: &[(u32, u32)]) -> Bridge {
        Bridge::new(chip(gpios, stores), gpios.to_vec(), [])
    }

    /// The chip of [`bridge`].
    fn chip(gpios: &[u8], stores: &[(u32, u32)]) -> Esp32s3 {
        chip_after(gpios, &[], stores)
    }

    /// The chip of [`bridge`], which runs the instructions `first` before the stores.
    fn chip_after(gpios: &[u8], first: &[u8], stores: &[(u32, u32)]) -> Esp32s3 {
        chip_with_tail(gpios, first, stores, &[0x06, 0xff, 0xff])
    }

    /// The chip of [`bridge`], which runs `first`, then `stores`, then `tail`.
    fn chip_with_tail(gpios: &[u8], first: &[u8], stores: &[(u32, u32)], tail: &[u8]) -> Esp32s3 {
        const BASE: u32 = 0x4037_0000;
        let mut image: Vec<u8> = stores
            .iter()
            .flat_map(|&(addr, value)| [addr, value])
            .flat_map(u32::to_le_bytes)
            .collect();
        let entry = BASE + image.len() as u32;
        image.extend(first);
        for k in 0..stores.len() as u32 {
            for (t, literal) in [(2u8, 2 * k), (3, 2 * k + 1)] {
                let pc = BASE + image.len() as u32;
                let imm = ((BASE + 4 * literal).wrapping_sub((pc + 3) & !3) as i32 >> 2) as u16;
                image.extend([t << 4 | 1, imm as u8, (imm >> 8) as u8]);
            }
            image.extend([0x32, 0x62, 0x00]);
        }
        image.extend(tail);
        Esp32s3::new(gpios, entry, [(BASE, image.as_slice())], None)
    }

    /// A bridge with its radio that enables CPU interrupt 1 at level 0 and routes the power
    /// interrupt to it, then sets a TBTT every TU with no ahead time at TSF 0 and latches it,
    /// and enables TBTT 0 and its interrupt with the sixth store, 21 cycles in, where TSF 0
    /// makes that TBTT fall due. The core then takes the interrupt and fetches its vector, where nothing is
    /// mapped.
    fn tbtt_bridge() -> Bridge {
        // `movi a7, 2`, `wsr a7, INTENABLE`, `movi a7, 0` and `wsr a7, PS`.
        let first = [
            0x72, 0xa0, 0x02, 0x70, 0xe4, 0x13, 0x72, 0xa0, 0x00, 0x70, 0xe6, 0x13,
        ];
        let mut chip = chip_after(
            &[],
            &first,
            &[
                (0x600c_2000 + 4 * crate::s3::wifi::PWR_SOURCE, 1),
                (0x6003_5030, 1),
                (0x6003_5020, 0),
                (0x6003_500c, 1 << 8),
                (0x6003_5028, 0x9c00_0000),
                (0x6003_5110, 1 << 4),
            ],
        );
        chip.use_radio();
        Bridge::new(chip, Vec::new(), [])
    }

    /// Each stop of a [`tbtt_bridge`] run to 1 us, stepped through `split` first, and the fault
    /// the bridge holds after it. Each comes from the first call whose limit reaches it.
    fn tbtt_stops(split: Option<Time>) -> Vec<(Time, Option<(Time, Fault)>)> {
        let mut core = tbtt_bridge();
        let mut seen = Vec::new();
        let mut served = None;
        for limit in split.into_iter().chain([Time::from_ps(1_000_000)]) {
            while let Some(stop) = core.run_until(limit) {
                assert!(
                    served.is_none_or(|served| stop.at > served),
                    "{stop:?} after a call to {served:?} returned"
                );
                seen.push((stop.at, core.fault));
            }
            served = Some(limit);
        }
        seen
    }

    /// The TBTT due at the store that armed it raises the power interrupt there, and the core's
    /// fetch of its vector stops the run at the same time through whichever call first reaches
    /// it, however the run splits around it.
    #[test]
    fn a_tbtt_due_at_its_arming_store_stops_at_its_interrupt_however_the_run_splits() {
        let straight = tbtt_stops(None);
        let [(stop, Some((fault_at, Fault::UnmappedFetch(pc))))] = straight[..] else {
            panic!("{straight:?}");
        };
        // The arming store ends 21 cycles in and the fetch comes five cycles later, at
        // 26 cycles of 25 ns.
        assert_eq!(
            (stop, fault_at, pc.pc),
            (Time::from_ps(650_000), stop, 0x4000_0300)
        );
        let arming = stop.as_ps();
        let near = (0..120).flat_map(|t| {
            let ps = arming - time(Tick(t)).as_ps();
            [ps - 1, ps, ps + 1]
        });
        for ps in near.chain([arming / 2, arming + 10_000, arming + 50_000]) {
            let split = Time::from_ps(ps);
            assert_eq!(tbtt_stops(Some(split)), straight, "split at {ps} ps");
        }
    }

    /// An input at a landing the copy has served refuses a pulse at that landing's tick. The
    /// refusal stops the next picosecond and never past a call's limit.
    #[test]
    fn a_refusal_at_a_served_landing_stops_the_next_picosecond() {
        let mut core = i2c_bridge();
        core.input(Time::ZERO, &[true, true]);
        let levels = |core: &Bridge| core.drive().iter().map(|d| *d != Drive::Low).collect();
        let released = loop {
            let stop = core
                .run_until(Time::from_ps(10_000_000))
                .expect("the bus moves");
            let now: Vec<bool> = levels(&core);
            core.input(stop.at, &now);
            if now == [true, false] {
                break stop.at;
            }
        };
        let landing = Time::from_ps(released.as_ps() + 25_000);
        assert_eq!(core.run_until(landing), None);
        core.input(landing, &[false, false]);
        assert_eq!(core.run_until(landing), None, "a stop past the limit");
        assert!(core.fault.is_none(), "a held refusal is not yet recorded");
        let next = Time::from_ps(landing.as_ps() + 1);
        assert_eq!(
            core.run_until(next).map(|stop| stop.at),
            Some(next),
            "the refusal"
        );
        assert!(
            matches!(
                core.fault,
                Some((at, Fault::Refused(Refused::Register("I2C0", "glitch"), _))) if at == next
            ),
            "{:?}",
            core.fault
        );
    }

    /// A console send before the chip first powers is lost, and a later one lands at its time
    /// from power-on, whether the supply or `CHIP_PU` came up last.
    #[test]
    fn a_late_power_on_rebases_the_console_as_a_chip_pu_release_does() {
        let us = |n: u64| Time::from_ps(n * 1_000_000);
        let usb = |at_zero: &[bool]| {
            let sends = [(us(5), b"a".as_slice()), (us(15), b"b".as_slice())];
            let mut core = Bridge::new(chip(&[], &[]), Vec::new(), sends);
            core.input(Time::ZERO, at_zero);
            core.input(us(10), &[true, true]);
            core.chip.soc.usb
        };
        // Only `b`, 5 us after power-on.
        let mut rebased = chip(&[], &[]);
        rebased.receive(tick_at_or_after(us(5)), b"b");
        assert_eq!(
            usb(&[true, true, false]),
            rebased.soc.usb,
            "CHIP_PU released at 10 us"
        );
        assert_eq!(usb(&[false, true]), rebased.soc.usb, "supply up at 10 us");
    }

    /// GPIO0 and GPIO1 wired. The train is four entries of 8 and 8 at divider 1, so it starts
    /// at 875,000 ps and ends at 2,475,000 ps.
    fn rmt_bridge(reroute: bool) -> Bridge {
        const RMT: u32 = 0x6001_6000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const SYSTEM: u32 = 0x600c_0000;
        let symbol = 8u32 | 1 << 15 | 8 << 16;
        let mut stores = vec![
            (SYSTEM + 0x18, 0xf9c1_e06f | 1 << 9),
            (SYSTEM + 0x20, 1 << 9),
            (SYSTEM + 0x20, 0),
            (IO_MUX + 4, 1 << 12),
            (GPIO + 0x554, 81),
            (RMT + 0xc0, 1 | 1 << 24 | 1 << 26),
        ];
        for index in 0..4u32 {
            stores.push((RMT + 0x800 + 4 * index, symbol));
        }
        stores.push((RMT + 0x810, 0));
        stores.push((RMT + 0x20, 1 | 1 << 4 | 1 << 6 | 1 << 8 | 1 << 16));
        if reroute {
            stores.extend([
                (GPIO + 0x554, 0x100),
                (IO_MUX + 8, 1 << 12),
                (GPIO + 0x558, 81),
            ]);
        }
        bridge(&[0, 1], &stores)
    }

    fn pulses_of(sent: &Sent) -> (&Pulses, usize) {
        match &sent.kind {
            SentKind::Pulses { pulses, output } => (pulses, *output),
            other => panic!("{other:?}"),
        }
    }

    /// Runs to the first stop that sends, and returns what it sent, and the times of the stops
    /// before it.
    fn first_sent(core: &mut Bridge) -> (Vec<Sent>, Vec<Time>) {
        let mut stops = Vec::new();
        loop {
            let stop = core
                .run_until(Time::from_ps(5_000_000))
                .expect("the train ends");
            if stop.record {
                let mut sent = Vec::new();
                core.take_sent(|record| sent.push(record));
                return (sent, stops);
            }
            stops.push(stop.at);
        }
    }

    #[test]
    fn a_reroute_during_the_train_keeps_the_start_pad() {
        let mut core = rmt_bridge(true);
        let (sent, images) = first_sent(&mut core);
        let [record] = &sent[..] else {
            panic!("gpio1 sends no second record: {sent:?}");
        };
        assert!(
            images
                .iter()
                .any(|at| *at > record.start && *at < record.end),
            "the pad moves while the train runs: {images:?}"
        );
        assert_eq!(record.pin, "GPIO0");
        assert_eq!(pulses_of(record).1, 0);
        assert_eq!(pulses_of(record).0.pulses.len(), 8);
    }

    #[test]
    fn a_cut_inside_an_entry_returns_the_pairs_read_by_then() {
        let mut core = rmt_bridge(false);
        let opened = Time::from_ps(400_000);
        // GPIO0 powers on pulled up. The IO_MUX store releases the pull-up, and the RMT
        // routing then drives the pad low.
        let mut drives = Vec::new();
        while let Some(stop) = core.run_until(opened) {
            assert!(!stop.record);
            drives.push(core.drive()[0]);
        }
        assert_eq!(drives, [Drive::Off, Drive::Low]);
        let mid = Time::from_ps(1_868_750);
        let flying = core.flying(mid);
        assert_eq!(flying.len(), 1);
        assert_eq!(flying[0].pin, "GPIO0");
        assert_eq!(flying[0].start, Time::from_ps(875_000));
        assert_eq!(flying[0].end, Time::from_ps(mid.as_ps() + 1));
        let (pulses, output) = pulses_of(&flying[0]);
        assert_eq!(output, 0);
        assert_eq!(
            pulses.pulses.as_ref(),
            &[
                (true, 200_000),
                (false, 200_000),
                (true, 200_000),
                (false, 200_000),
                (true, 200_000),
            ]
        );
    }

    #[test]
    fn a_copy_short_of_the_cut_does_not_count_as_idle() {
        let mut core = rmt_bridge(false);
        let early = Time::from_ps(400_000);
        let mid = Time::from_ps(1_868_750);
        while core.run_until(early).is_some() {}
        assert!(core.nothing_through(early));
        assert!(!core.nothing_through(mid));
    }

    #[test]
    fn a_fault_cut_inside_a_train_the_copy_already_finished_keeps_the_pairs() {
        let mut ahead = rmt_bridge(false);
        let mid = Time::from_ps(1_868_750);
        let mut finished = false;
        while let Some(stop) = ahead.run_until(Time::from_ps(5_000_000)) {
            if stop.record {
                finished = true;
                break;
            }
        }
        assert!(finished, "the copy ran to the train's end");
        assert!(ahead.served.is_some_and(|served| served > mid));
        assert!(
            !ahead.nothing_through(mid),
            "the finished train still covers the cut"
        );
        let mut committed = rmt_bridge(false);
        while committed.run_until(mid).is_some() {}
        let flying = committed.in_flight(&ahead, mid);
        assert_eq!(flying.len(), 1);
        assert_eq!(flying[0].end, Time::from_ps(mid.as_ps() + 1));
        assert_eq!(pulses_of(&flying[0]).0.pulses.len(), 5);
    }

    /// GPIO0 and GPIO21 wired. LEDC channel 0 sends half of 2 steps on GPIO21 at 20 MHz, an
    /// edge every 25 ns. With `rmt`, the train of [`rmt_bridge`] then starts on GPIO0.
    fn pwm_bridge(rmt: bool) -> Bridge {
        const LEDC: u32 = 0x6001_9000;
        const RMT: u32 = 0x6001_6000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const SYSTEM: u32 = 0x600c_0000;
        let mut stores = vec![
            (SYSTEM + 0x18, 0xf9c1_e06f | 1 << 9 | 1 << 11),
            (IO_MUX + 0x58, 1 << 12 | 3 << 10 | 1 << 9),
            (GPIO + 0x5a8, 73),
            (GPIO + 0x24, 1 << 21),
            (LEDC + 0xd0, 3),
            (LEDC + 0xa0, 1 | 256 << 4 | 1 << 25),
            (LEDC + 0x08, 1 << 4),
            (LEDC + 0x0c, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10),
            (LEDC, 1 << 2 | 1 << 4),
        ];
        if rmt {
            let symbol = 8u32 | 1 << 15 | 8 << 16;
            stores.extend([
                (SYSTEM + 0x20, 1 << 9),
                (SYSTEM + 0x20, 0),
                (IO_MUX + 4, 1 << 12),
                (GPIO + 0x554, 81),
                (RMT + 0xc0, 1 | 1 << 24 | 1 << 26),
            ]);
            for index in 0..4u32 {
                stores.push((RMT + 0x800 + 4 * index, symbol));
            }
            stores.push((RMT + 0x810, 0));
            stores.push((RMT + 0x20, 1 | 1 << 4 | 1 << 6 | 1 << 8 | 1 << 16));
        }
        bridge(&[0, 21], &stores)
    }

    /// The ticks, as times, where the PWM moves GPIO21 within the first 5 us: each 1 ps before
    /// the stop where its drive lands, which no tick starts.
    fn pwm_edges(mut core: Bridge) -> Vec<Time> {
        let mut edges = Vec::new();
        let mut level = core.drive()[1];
        while let Some(stop) = core.run_until(Time::from_ps(5_000_000)) {
            let edge = Time::from_ps(stop.at.as_ps() - 1);
            if core.drive()[1] != level && time(tick(edge)) == edge {
                edges.push(edge);
            }
            level = core.drive()[1];
        }
        edges
    }

    /// The copy the engine commits at the last stop by `at`, and the copy it runs on from
    /// there to `at`, in calls that end at each of `splits` first.
    fn landed_at(core: Bridge, splits: &[Time], at: Time) -> (Bridge, Bridge) {
        let mut committed = core;
        for &limit in splits.iter().chain([&at]) {
            loop {
                let mut ahead = committed.clone();
                if ahead.run_until(limit).is_none() {
                    if limit == at {
                        return (committed, ahead);
                    }
                    committed = ahead;
                    break;
                }
                committed = ahead;
            }
        }
        unreachable!("the last limit is the cut")
    }

    /// A run that ends on a tick where the PWM moves GPIO21 holds that drive for 1 ps later,
    /// has served its end and sends nothing, however its calls split.
    #[test]
    fn a_cut_on_a_pwm_edge_is_served_and_sends_nothing() {
        let edges = pwm_edges(pwm_bridge(false));
        assert!(edges.len() > 100, "{edges:?}");
        let at = edges[2];
        let early = Time::from_ps(at.as_ps() - 30_000);
        for splits in [&[][..], &[early], &[early, at]] {
            let (committed, ahead) = landed_at(pwm_bridge(false), splits, at);
            assert!(
                matches!(ahead.held, Some((held, Held::Moved)) if held.as_ps() == at.as_ps() + 1)
            );
            assert_eq!(ahead.served, Some(at));
            assert!(ahead.nothing_through(at));
            assert!(committed.in_flight(&ahead, at).is_empty());
            assert!(committed.flying(at).is_empty());
        }
    }

    /// A run that ends on a tick where the PWM moves GPIO21 while GPIO0's train is still
    /// sending hands on the pairs read by then, as a cut 1 ps after the tick does.
    #[test]
    fn a_cut_on_a_pwm_edge_inside_a_train_keeps_the_pairs() {
        let edges = pwm_edges(pwm_bridge(true));
        let at = edges
            .into_iter()
            .find(|&edge| {
                let (_, ahead) = landed_at(pwm_bridge(true), &[], edge);
                ahead.chip.transmission_open(ahead.to_tick(edge))
                    && ahead
                        .chip
                        .transmission_open(Tick(ahead.to_tick(edge).0 + 1))
            })
            .expect("an edge inside the train");
        let (committed, ahead) = landed_at(pwm_bridge(true), &[], at);
        assert!(!ahead.nothing_through(at));
        let flying = committed.in_flight(&ahead, at);
        let [record] = &flying[..] else {
            panic!("one record: {flying:?}");
        };
        assert_eq!(record.pin, "GPIO0");
        assert_eq!(record.end, Time::from_ps(at.as_ps() + 1));
        let later = Time::from_ps(at.as_ps() + 1);
        let (committed, ahead) = landed_at(pwm_bridge(true), &[], later);
        let [after] = &committed.in_flight(&ahead, later)[..] else {
            panic!("one record 1 ps later");
        };
        assert_eq!(
            pulses_of(record).0.pulses.as_ref(),
            pulses_of(after).0.pulses.as_ref()
        );
    }

    /// A chip that drives GPIO0 high loses its supply twice. While unpowered it releases GPIO0 and
    /// runs nothing, and each return starts its program again after a power-on reset.
    #[test]
    fn supply_loss_releases_drives_and_each_return_starts_the_chip_again() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        // Route GPIO0 as output and drive it high, then spin.
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        let mut core = bridge(&[0], &stores);
        // Powered at t = 0 (GPIO0 low, supply high).
        core.input(Time::ZERO, &[false, true]);
        let mut drove_high = None;
        while let Some(stop) = core.run_until(Time::from_ps(5_000_000)) {
            if core.drive()[0] == Drive::High {
                drove_high = Some(stop.at);
                break;
            }
            assert!(stop.at < Time::from_ps(5_000_000));
        }
        assert!(
            drove_high.is_some(),
            "GPIO0 should drive high while powered"
        );
        assert_eq!(core.run_until(Time::from_ps(5_000_000)), None);

        // Drop supply at 5 us: `input` must not change drive immediately.
        let drop_at = Time::from_ps(5_000_000);
        core.input(drop_at, &[true, false]);
        assert_eq!(core.drive()[0], Drive::High, "input leaves drive unchanged");
        // 1 ps later, the chip stops and releases GPIO0 to Off.
        let release = core
            .run_until(Time::from_ps(10_000_000))
            .expect("release stop");
        assert_eq!(release.at, Time::from_ps(drop_at.as_ps() + 1));
        assert_eq!(core.drive()[0], Drive::Off);
        assert!(!core.pulled_down()[0]);
        assert!(!core.strong_pull_up()[0]);
        assert!(core.fault().is_none());
        // Runs nothing while unpowered.
        assert_eq!(core.run_until(Time::from_ps(50_000_000)), None);
        assert!(core.fault().is_none());

        let us = |us: u64| Time::from_ps(us * 1_000_000);
        for back in [us(50), us(70)] {
            core.input(back, &[false, true]);
            let start = core.run_until(us(100)).expect("the power-on drives");
            assert_eq!(start.at.as_ps(), back.as_ps() + 1);
            assert_eq!(core.drive()[0], Drive::PullUp);
            core.input(start.at, &[true, true]);
            let mut at = start.at;
            while core.drive()[0] != Drive::High {
                at = core.run_until(us(100)).expect("the program's store").at;
            }
            // As long after the return as after t = 0.
            assert_eq!(at.as_ps() - back.as_ps(), drove_high.unwrap().as_ps());
            let state = super::super::RTC_CNTL_RESET_STATE_REG;
            assert_eq!(core.chip.load_word(state).unwrap() & 0xfff, 0x041);
            let gone = Time::from_ps(back.as_ps() + 10_000_000);
            assert_eq!(core.run_until(gone), None);
            core.input(gone, &[true, false]);
            let release = core.run_until(us(100)).expect("release stop");
            assert_eq!(release.at.as_ps(), gone.as_ps() + 1);
            assert_eq!(core.drive()[0], Drive::Off);
        }
        assert_eq!(core.fault(), None);
    }

    /// A return that lasts less than the boot strap's reading leaves no strap to read while the
    /// chip is off again, when every pin reads low.
    #[test]
    fn a_supply_that_returns_for_a_moment_reads_no_strap_while_off() {
        let mut core = bridge(&[0], &[]);
        core.input(Time::ZERO, &[true, true]);
        for (at, supplied) in [(5, false), (10, true)] {
            assert_eq!(core.run_until(Time::from_ps(at)), None);
            core.input(Time::from_ps(at), &[false, supplied]);
            let moved = core.run_until(Time::from_ps(at + 1)).expect("the pads");
            core.input(moved.at, &[false, supplied && at != 10]);
        }
        while core.run_until(Time::from_ps(1_000_000)).is_some() {}
        assert_eq!(core.fault(), None);
        assert_eq!(core.drive()[0], Drive::Off);
    }

    /// The windows in which a bus runs on its pads stay at their times through each start, whose
    /// tick 0 is a new one.
    #[test]
    fn the_windows_of_an_i2c_bus_stay_at_their_times_as_the_chip_starts_again() {
        let us = |us: u64| Time::from_ps(us * 1_000_000);
        let mut core = i2c_bridge();
        let hold = mcu::I2cHold {
            min_low_ps: 300_001,
            target_hold_ps: 300_000,
        };
        core.hold_i2c(&[(0, 1)], hold, 3, Vec::new(), &[us(50)..us(60)], &[]);
        for (at, supplied) in [(0, false), (5, true), (10, false), (20, true)] {
            core.input(us(at), &[true, true, supplied]);
            while core.run_until(us(at + 1)).is_some() {}
        }
        let moves = &core.chip.soc.i2c_armed.as_ref().expect("armed").moves;
        let times = moves
            .iter()
            .map(|w| core.tick_time(w.start)..core.tick_time(w.end));
        assert_eq!(times.collect::<Vec<_>>(), [us(50)..us(60)]);
    }

    /// A chip that starts unpowered at t = 0 runs normally once its supply first comes.
    #[test]
    fn starting_unpowered_then_powering_once_runs_normally() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        // Include GPIO20 so power-on USB D+ pull-up is tested too.
        let mut core = bridge(&[0, 20], &stores);
        assert_eq!(core.drive()[1], Drive::PullUp);
        assert!(core.strong_pull_up()[1]);

        // Unpowered at t = 0: releases USB pull-up 1 ps later and runs nothing.
        core.input(Time::ZERO, &[false, false, false]);
        let release = core.run_until(Time::from_ps(10_000_000)).expect("release");
        assert_eq!(release.at, Time::from_ps(1));
        assert_eq!(core.drive(), &[Drive::Off, Drive::Off]);
        assert_eq!(core.strong_pull_up(), &[false, false]);
        assert_eq!(core.run_until(Time::from_ps(10_000_000)), None);
        assert!(core.fault().is_none());

        // First power-on at 10 us: restores power-on drive and executes stores cleanly.
        let on_at = Time::from_ps(10_000_000);
        core.input(on_at, &[false, false, true]);
        let restore = core.run_until(Time::from_ps(20_000_000)).expect("restore");
        assert_eq!(restore.at, Time::from_ps(on_at.as_ps() + 1));
        assert_eq!(core.drive()[1], Drive::PullUp);
        assert!(core.strong_pull_up()[1]);

        let mut drove_high = false;
        while let Some(stop) = core.run_until(Time::from_ps(20_000_000)) {
            if core.drive()[0] == Drive::High {
                drove_high = true;
                assert!(stop.at > on_at);
                break;
            }
        }
        assert!(drove_high, "chip should run after first power-on");
        assert!(core.fault().is_none());
    }

    /// GPIO5 on LEDC channel 0 (6-bit XTAL timer at 50% duty, an edge every 384 ticks) and GPIO43
    /// on UART0 TXD sending three alternating bytes (600 ticks per bit), then spinning or sleeping
    /// in `WAITI`.
    fn uart_ledc_bridge(waiti: bool) -> Bridge {
        const UART0: u32 = 0x6000_0000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const LEDC: u32 = 0x6001_9000;
        const SYSTEM: u32 = 0x600c_0000;
        let stores = [
            // GPIO5 -> LEDC channel 0 (signal 73)
            (IO_MUX + 4 + 4 * 5, 1 << 12),
            (GPIO + 0x554 + 4 * 5, 73),
            (GPIO + 0x24, 1 << 5),
            // Enable LEDC clock, pick XTAL, 6-bit timer 0 (period 768 ticks), 50% duty
            (SYSTEM + 0x18, 0xf9c1_e06f | 1 << 11),
            (LEDC + 0xd0, 3),
            (LEDC + 0xa0, 6 | (256 << 4) | (1 << 25)),
            (LEDC + 0x08, 32 << 4),
            (LEDC + 0x0c, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10),
            (LEDC, 1 << 2 | 1 << 4),
            // GPIO43 -> UART0 TXD (signal 12)
            (IO_MUX + 4 + 4 * 43, 1 << 12),
            (GPIO + 0x554 + 4 * 43, 12),
            // UART0 on XTAL, clkdiv 50 (600 ticks/bit), no idle gap, three bytes
            (UART0 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART0 + 0x14, 50),
            (UART0 + 0x48, 256),
            (UART0, 0x55),
            (UART0, 0xaa),
            (UART0, 0x55),
        ];
        let tail: &[u8] = if waiti {
            // `waiti 0`, then `j .`
            &[0x00, 0x70, 0x00, 0x06, 0xff, 0xff]
        } else {
            &[0x06, 0xff, 0xff]
        };
        Bridge::new(
            chip_with_tail(&[5, 43], &[], &stores, tail),
            vec![5, 43],
            [],
        )
    }

    type UartLedcTrace = (Vec<(Time, [Drive; 2])>, Vec<(u8, u8, Time, Time)>);

    fn run_uart_ledc(waiti: bool, splits: &[Time], end: Time) -> UartLedcTrace {
        let mut core = uart_ledc_bridge(waiti);
        let levels = |core: &Bridge| {
            let d = core.drive();
            [d[0] != Drive::Low, d[1] != Drive::Low]
        };
        core.input(Time::ZERO, &levels(&core));
        let mut stops = Vec::new();
        let mut reached: Option<Time> = None;
        for limit in splits.iter().copied().chain([end]) {
            if reached.is_some_and(|r| limit <= r) {
                continue;
            }
            while let Some(stop) = core.run_until(limit) {
                assert!(
                    reached.is_none_or(|r| stop.at > r),
                    "stop {:?} not after reached {:?} (limit {:?})",
                    stop.at,
                    reached,
                    limit
                );
                assert!(
                    stop.at <= limit,
                    "stop {:?} past limit {:?}",
                    stop.at,
                    limit
                );
                let d = core.drive();
                stops.push((stop.at, [d[0], d[1]]));
                core.input(stop.at, &levels(&core));
                reached = Some(stop.at);
            }
            reached = Some(limit);
        }
        assert_eq!(core.fault(), None);
        let mut frames = Vec::new();
        core.deliver(
            end,
            |frame| frames.push((frame.usart, frame.byte, frame.start, frame.end)),
            |_| {},
        );
        (stops, frames)
    }

    /// UART0 TX and LEDC PWM on netted pads keep strictly increasing stop times and identical
    /// drives and serial frames however `run_until` splits around UART edges, whether spinning or
    /// sleeping in `WAITI`.
    #[test]
    fn uart_tx_and_ledc_stops_stay_in_order_however_the_run_splits() {
        let end = Time::from_ps(50_000_000);
        let straight = run_uart_ledc(false, &[], end);
        let straight_waiti = run_uart_ledc(true, &[], end);
        assert_eq!(straight, straight_waiti);

        let bytes: Vec<u8> = straight.1.iter().map(|&(_, b, ..)| b).collect();
        assert_eq!(bytes, vec![0x55, 0xaa, 0x55]);
        let ledc_edges = straight
            .0
            .windows(2)
            .filter(|w| w[0].1[0] != w[1].1[0])
            .count();
        let uart_edge_times: Vec<Time> = straight
            .0
            .windows(2)
            .filter(|w| w[0].1[1] != w[1].1[1])
            .map(|w| w[1].0)
            .collect();
        assert!(ledc_edges >= 20, "expected LEDC edges, got {ledc_edges}");
        assert!(
            uart_edge_times.len() >= 20,
            "expected UART edges, got {}",
            uart_edge_times.len()
        );

        // Split right before, on, and after every UART edge tick, including the previous tick so
        // the chip's `now` lands directly on the UART edge.
        for &edge_at in &uart_edge_times {
            for delta in [2085u64, 2084, 2083, 1, 0] {
                let split = Time::from_ps(edge_at.as_ps().saturating_sub(delta));
                assert_eq!(
                    run_uart_ledc(false, &[split], end),
                    straight,
                    "spin split at {split:?} near UART edge {edge_at:?}"
                );
                assert_eq!(
                    run_uart_ledc(true, &[split], end),
                    straight_waiti,
                    "waiti split at {split:?} near UART edge {edge_at:?}"
                );
            }
        }

        // Multi-split runs with seeded arbitrary picosecond limits (as live `play` produces).
        for seed in 1..=5u64 {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut splits = Vec::new();
            let mut t = 0u64;
            while t < end.as_ps() {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                t = t.saturating_add(1 + (state % 750_000));
                if t < end.as_ps() {
                    splits.push(Time::from_ps(t));
                }
            }
            assert_eq!(
                run_uart_ledc(false, &splits, end),
                straight,
                "random spin splits seed {seed}"
            );
            assert_eq!(
                run_uart_ledc(true, &splits, end),
                straight_waiti,
                "random waiti splits seed {seed}"
            );
        }
    }

    /// Splitting a run so the chip stops directly on a UART TX edge must still settle that edge
    /// before the stop bit ends, so `TX_DONE` wakes `WAITI` at the same time as an unsplit run.
    #[test]
    fn a_split_on_a_uart_tx_edge_still_wakes_tx_done_at_the_same_time() {
        const UART0: u32 = 0x6000_0000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const INTERRUPT_CORE0: u32 = 0x600c_2000;
        let stores = [
            (IO_MUX + 4 + 4 * 43, 1 << 12),
            (GPIO + 0x554 + 4 * 43, 12),
            (INTERRUPT_CORE0 + 4 * 27, 1),
            (UART0 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART0 + 0x14, 50),
            (UART0 + 0x48, 256),
            (UART0 + 0x10, 1 << 14),
            (UART0 + 0x0c, 1 << 14),
            (UART0, 0x55),
        ];
        // `movi a7, 2`, `wsr a7, INTENABLE`, `movi a7, 0`, `wsr a7, PS`, `waiti 0`, `j .`
        let tail = [
            0x72, 0xa0, 0x02, 0x70, 0xe4, 0x13, 0x72, 0xa0, 0x00, 0x70, 0xe6, 0x13, 0x00, 0x70,
            0x00, 0x06, 0xff, 0xff,
        ];
        let build = || Bridge::new(chip_with_tail(&[43], &[], &stores, &tail), vec![43], []);
        let end = Time::from_ps(20_000_000);
        let run = |split: Option<Time>| {
            let mut core = build();
            core.input(Time::ZERO, &[core.drive()[0] != Drive::Low]);
            let mut stops = Vec::new();
            let mut reached = None;
            for limit in split.into_iter().chain([end]) {
                while let Some(stop) = core.run_until(limit) {
                    assert!(reached.is_none_or(|r| stop.at > r));
                    stops.push((stop.at, core.drive()[0]));
                    core.input(stop.at, &[core.drive()[0] != Drive::Low]);
                    reached = Some(stop.at);
                }
                reached = Some(limit);
            }
            (stops, core.fault())
        };

        let straight = run(None);
        assert!(
            matches!(
                straight.1,
                Some((_, mcu::Fault::UnmappedFetch(pc))) if pc.pc == 0x4000_0300
            ),
            "TX_DONE should wake WAITI into the level-1 vector: {:?}",
            straight.1
        );
        let last_edge = straight
            .0
            .windows(2)
            .filter(|w| w[0].1 != w[1].1)
            .map(|w| w[1].0)
            .next_back()
            .expect("at least one TX edge");
        for delta in [2085u64, 2084, 2083, 1, 0] {
            let split = Time::from_ps(last_edge.as_ps().saturating_sub(delta));
            assert_eq!(run(Some(split)), straight, "split at {split:?}");
        }
    }

    /// GPIO43 on UART0 TXD (XTAL clkdiv 30, 360 ticks/bit) and GPIO16 on UART1 TXD (XTAL clkdiv
    /// 33, 396 ticks/bit), started one store (36 ticks) apart. With `10*360 == 36 + 9*396` and
    /// `21*360 == 36 + 19*396`, both ports land moving TX edges on the same tick — once when
    /// UART0's frame end queues a start bit on UART1's stop bit, and once mid-frame on both.
    fn two_uart_bridge(waiti: bool) -> Bridge {
        const UART0: u32 = 0x6000_0000;
        const UART1: u32 = 0x6001_0000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const SYSTEM: u32 = 0x600c_0000;
        let stores = [
            (SYSTEM + 0x18, 0xf9c1_e06f),
            // GPIO43 -> UART0 TXD (signal 12)
            (IO_MUX + 4 + 4 * 43, 1 << 12),
            (GPIO + 0x554 + 4 * 43, 12),
            // GPIO16 -> UART1 TXD (signal 15)
            (IO_MUX + 4 + 4 * 16, 1 << 12),
            (GPIO + 0x554 + 4 * 16, 15),
            // UART0 on XTAL, clkdiv 30 (360 ticks/bit), no idle gap
            (UART0 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART0 + 0x14, 30),
            (UART0 + 0x48, 256),
            // UART1 on XTAL, clkdiv 33 (396 ticks/bit), no idle gap
            (UART1 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART1 + 0x14, 33),
            (UART1 + 0x48, 256),
            // Start UART0 then UART1 one store (36 ticks) later, three bytes each.
            (UART0, 0x55),
            (UART1, 0x55),
            (UART0, 0xaa),
            (UART1, 0x55),
            (UART0, 0x55),
            (UART1, 0xaa),
        ];
        let tail: &[u8] = if waiti {
            // `waiti 0`, then `j .`
            &[0x00, 0x70, 0x00, 0x06, 0xff, 0xff]
        } else {
            &[0x06, 0xff, 0xff]
        };
        Bridge::new(
            chip_with_tail(&[43, 16], &[], &stores, tail),
            vec![43, 16],
            [],
        )
    }

    fn run_two_pin(mut core: Bridge, splits: &[Time], end: Time) -> UartLedcTrace {
        let levels = |core: &Bridge| {
            let d = core.drive();
            [d[0] != Drive::Low, d[1] != Drive::Low]
        };
        core.input(Time::ZERO, &levels(&core));
        let mut stops = Vec::new();
        let mut reached: Option<Time> = None;
        for limit in splits.iter().copied().chain([end]) {
            if reached.is_some_and(|r| limit <= r) {
                continue;
            }
            while let Some(stop) = core.run_until(limit) {
                assert!(
                    reached.is_none_or(|r| stop.at > r),
                    "stop {:?} not after reached {:?} (limit {:?})",
                    stop.at,
                    reached,
                    limit
                );
                assert!(
                    stop.at <= limit,
                    "stop {:?} past limit {:?}",
                    stop.at,
                    limit
                );
                let d = core.drive();
                stops.push((stop.at, [d[0], d[1]]));
                core.input(stop.at, &levels(&core));
                reached = Some(stop.at);
            }
            reached = Some(limit);
        }
        assert_eq!(core.fault(), None);
        let mut frames = Vec::new();
        core.deliver(
            end,
            |frame| frames.push((frame.usart, frame.byte, frame.start, frame.end)),
            |_| {},
        );
        (stops, frames)
    }

    /// Two netted UARTs that both transmit and land TX edges on the same tick keep strictly
    /// increasing stop times, land both edges together, and produce identical drives and serial
    /// frames however `run_until` splits.
    #[test]
    fn two_uarts_sending_on_the_same_tick_stay_in_order_however_the_run_splits() {
        let end = Time::from_ps(40_000_000);
        let straight = run_two_pin(two_uart_bridge(false), &[], end);
        let straight_waiti = run_two_pin(two_uart_bridge(true), &[], end);
        assert_eq!(straight, straight_waiti);

        let u0_frames: Vec<(u8, Time, Time)> = straight
            .1
            .iter()
            .filter(|&&(usart, ..)| usart == 1)
            .map(|&(_, b, start, end)| (b, start, end))
            .collect();
        let u1_frames: Vec<(u8, Time, Time)> = straight
            .1
            .iter()
            .filter(|&&(usart, ..)| usart == 2)
            .map(|&(_, b, start, end)| (b, start, end))
            .collect();
        assert_eq!(
            u0_frames.iter().map(|&(b, ..)| b).collect::<Vec<_>>(),
            vec![0x55, 0xaa, 0x55]
        );
        assert_eq!(
            u1_frames.iter().map(|&(b, ..)| b).collect::<Vec<_>>(),
            vec![0x55, 0x55, 0xaa]
        );

        let both_moved: Vec<Time> = straight
            .0
            .windows(2)
            .filter(|w| w[0].1[0] != w[1].1[0] && w[0].1[1] != w[1].1[1])
            .map(|w| w[1].0)
            .collect();
        assert!(
            both_moved.contains(&u0_frames[1].1),
            "expected UART0 frame-2 start bit ({:?}) to tie with UART1 edge: {both_moved:?}",
            u0_frames[1].1
        );
        assert!(
            both_moved
                .iter()
                .any(|&t| t > u0_frames[2].1 && t < u0_frames[2].2),
            "expected mid-frame tick tie during UART0 byte 3: {both_moved:?}"
        );

        let all_edges: Vec<Time> = straight
            .0
            .windows(2)
            .filter(|w| w[0].1 != w[1].1)
            .map(|w| w[1].0)
            .collect();
        for &edge_at in &all_edges {
            for delta in [2085u64, 2084, 2083, 1, 0] {
                let split = Time::from_ps(edge_at.as_ps().saturating_sub(delta));
                assert_eq!(
                    run_two_pin(two_uart_bridge(false), &[split], end),
                    straight,
                    "spin split at {split:?} near edge {edge_at:?}"
                );
                assert_eq!(
                    run_two_pin(two_uart_bridge(true), &[split], end),
                    straight_waiti,
                    "waiti split at {split:?} near edge {edge_at:?}"
                );
            }
        }

        for seed in 1..=5u64 {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut splits = Vec::new();
            let mut t = 0u64;
            while t < end.as_ps() {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                t = t.saturating_add(1 + (state % 500_000));
                if t < end.as_ps() {
                    splits.push(Time::from_ps(t));
                }
            }
            assert_eq!(
                run_two_pin(two_uart_bridge(false), &splits, end),
                straight,
                "random spin splits seed {seed}"
            );
            assert_eq!(
                run_two_pin(two_uart_bridge(true), &splits, end),
                straight_waiti,
                "random waiti splits seed {seed}"
            );
        }
    }

    /// When one UART's TX idle gap ends on the exact tick another UART has a moving TX edge,
    /// `settle_uart` must also queue the newly started byte's start-bit edge in the same `Moved`
    /// halt rather than leaving it for a second stop at the same time.
    #[test]
    fn a_uart_idle_gap_start_on_another_uarts_edge_tick_lands_in_one_stop() {
        const UART0: u32 = 0x6000_0000;
        const UART1: u32 = 0x6001_0000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const SYSTEM: u32 = 0x600c_0000;
        // UART1 starts two stores (72 ticks) before UART0. UART0 finishes byte 1 at t0 + 3600 and
        // holds a 3-bit idle gap through t0 + 4680 == t1 + 4752 == t1 + 12*396 (UART1 byte 2's
        // bit-1 falling edge). The tail waits into the idle gap and queues UART0's second byte.
        let stores = [
            (SYSTEM + 0x18, 0xf9c1_e06f),
            (IO_MUX + 4 + 4 * 43, 1 << 12),
            (GPIO + 0x554 + 4 * 43, 12),
            (IO_MUX + 4 + 4 * 16, 1 << 12),
            (GPIO + 0x554 + 4 * 16, 15),
            (UART0 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART0 + 0x14, 30),
            (UART0 + 0x48, 256 | (3 << 10)),
            (UART1 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART1 + 0x14, 33),
            (UART1 + 0x48, 256),
            (UART1, 0x55),
            (UART1, 0x55),
            (UART0, 0x55),
        ];
        // `a2` holds `UART0` from the last store. Wait 85 loop iterations (~4080 ticks, inside
        // UART0's idle gap [t0+3600, t0+4680]), then write `0xaa` to `UART0` and spin.
        // `movi a7, 85`, `addi a7, a7, -1`, `bnez a7, -3`, `movi a6, 0xaa`, `s32i a6, a2, 0`, `j .`
        let tail = [
            0x72, 0xa0, 0x55, 0x72, 0xc7, 0xff, 0x56, 0x97, 0xff, 0x62, 0xa0, 0xaa, 0x62, 0x62,
            0x00, 0x06, 0xff, 0xff,
        ];
        let build = || {
            Bridge::new(
                chip_with_tail(&[43, 16], &[], &stores, &tail),
                vec![43, 16],
                [],
            )
        };
        let end = Time::from_ps(30_000_000);
        let straight = run_two_pin(build(), &[], end);

        let u0_frames: Vec<(u8, Time, Time)> = straight
            .1
            .iter()
            .filter(|&&(usart, ..)| usart == 1)
            .map(|&(_, b, start, end)| (b, start, end))
            .collect();
        let u1_frames: Vec<(u8, Time, Time)> = straight
            .1
            .iter()
            .filter(|&&(usart, ..)| usart == 2)
            .map(|&(_, b, start, end)| (b, start, end))
            .collect();
        assert_eq!(
            u0_frames.iter().map(|&(b, ..)| b).collect::<Vec<_>>(),
            vec![0x55, 0xaa]
        );
        assert_eq!(
            u1_frames.iter().map(|&(b, ..)| b).collect::<Vec<_>>(),
            vec![0x55, 0x55]
        );

        let both_moved: Vec<Time> = straight
            .0
            .windows(2)
            .filter(|w| w[0].1[0] != w[1].1[0] && w[0].1[1] != w[1].1[1])
            .map(|w| w[1].0)
            .collect();
        let idle_start = u0_frames[1].1;
        assert!(
            both_moved.contains(&idle_start),
            "expected UART0 idle-gap start ({idle_start:?}) to tie with UART1 edge: {both_moved:?}"
        );
        for &tie in &both_moved {
            for delta in [2085u64, 2084, 2083, 1, 0] {
                let split = Time::from_ps(tie.as_ps().saturating_sub(delta));
                assert_eq!(
                    run_two_pin(build(), &[split], end),
                    straight,
                    "split at {split:?} near tie {tie:?}"
                );
            }
        }
    }

    /// Pulling `CHIP_PU` low holds the chip in reset and releases all drives 1 ps later without
    /// mutating drives inside `input`; releasing `CHIP_PU` high restarts the firmware from entry
    /// with `RTC_CNTL_RESET_STATE_REG` holding `POWERON_RESET` (`0x01`).
    #[test]
    fn chip_pu_low_holds_in_reset_and_rising_restarts_with_poweron_reset_reason() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        let mut core = bridge(&[0, 20], &stores);

        // Powered and CHIP_PU high at t = 0: GPIO0 drives high, GPIO20 holds USB D+ pull-up.
        core.input(Time::ZERO, &[false, true, true, true, true]);
        let mut drove_high = false;
        while let Some(stop) = core.run_until(Time::from_ps(5_000_000)) {
            if core.drive()[0] == Drive::High {
                drove_high = true;
                break;
            }
            assert!(stop.at < Time::from_ps(5_000_000));
        }
        assert!(drove_high, "GPIO0 should drive high before CHIP_PU low");
        assert_eq!(core.drive()[1], Drive::PullUp);
        assert!(core.strong_pull_up()[1]);
        assert_eq!(core.run_until(Time::from_ps(5_000_000)), None);

        // Pull CHIP_PU low at 5 us: `input` leaves drives unchanged; 1 ps later all pads go Off.
        let fall_at = Time::from_ps(5_000_000);
        core.input(fall_at, &[true, true, true, true, false]);
        assert_eq!(core.drive()[0], Drive::High, "input leaves drive unchanged");
        let release = core
            .run_until(Time::from_ps(55_000_000))
            .expect("CHIP_PU release stop");
        assert_eq!(release.at, Time::from_ps(fall_at.as_ps() + 1));
        assert_eq!(core.drive(), &[Drive::Off, Drive::Off]);
        assert_eq!(core.pulled_down(), &[false, false]);
        assert_eq!(core.strong_pull_up(), &[false, false]);
        assert!(core.fault().is_none());

        // Held low for 50 us: chip stays in reset and emits no stops or faults.
        assert_eq!(core.run_until(Time::from_ps(55_000_000)), None);
        assert_eq!(core.drive(), &[Drive::Off, Drive::Off]);
        assert!(core.fault().is_none());

        // Release CHIP_PU high at 55 us: restores power-on drives 1 ps later, restarts firmware,
        // and sets RTC_CNTL_RESET_STATE_REG to POWERON_RESET (0x01) for both cores.
        let rise_at = Time::from_ps(55_000_000);
        core.input(rise_at, &[false, false, true, true, true]);
        assert_eq!(core.drive(), &[Drive::Off, Drive::Off]);
        let power_on = core
            .run_until(Time::from_ps(65_000_000))
            .expect("power-on drive stop");
        assert_eq!(power_on.at, Time::from_ps(rise_at.as_ps() + 1));
        assert_eq!(core.drive(), &[Drive::PullUp, Drive::PullUp]);
        assert!(core.strong_pull_up()[1]);
        // The pull-ups raise both pads, and GPIO0 straps the app's SPI boot.
        core.input(power_on.at, &[true, true, true, true, true]);

        let mut drove_high_again = false;
        while let Some(stop) = core.run_until(Time::from_ps(65_000_000)) {
            if core.drive()[0] == Drive::High {
                drove_high_again = true;
                assert!(stop.at > power_on.at);
                break;
            }
        }
        assert!(
            drove_high_again,
            "firmware should restart after CHIP_PU rises"
        );
        assert!(core.fault().is_none());
        let reset_state = core
            .chip
            .load_word(super::super::RTC_CNTL_RESET_STATE_REG)
            .unwrap();
        assert_eq!(
            reset_state & 0x3f,
            1,
            "PRO CPU reset cause must be POWERON_RESET (0x01), got {reset_state:#x}"
        );
        assert_eq!(
            (reset_state >> 6) & 0x3f,
            1,
            "APP CPU reset cause must be POWERON_RESET (0x01), got {reset_state:#x}"
        );
    }

    /// The flash goes on with an erase while `CHIP_PU` is low, so a chip let go before it is done
    /// starts when it is, however the run splits. A chip that also lost its supply lost the erase.
    #[test]
    fn a_chip_let_go_in_a_flash_erase_starts_when_the_flash_answers() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let us = |us: u64| Time::from_ps(us * 1_000_000);
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        let on = [true, true, true, true, true];
        let off = [false, false, true, true, false];
        let mut held = bridge(&[0, 20], &stores);
        held.input(Time::ZERO, &on);
        while held.run_until(us(5)).is_some() {}
        held.chip.soc.spi1.hold_busy(tick(us(100)));
        held.input(us(5), &off);
        while held.run_until(us(55)).is_some() {}

        for step in [1000, 7] {
            let mut core = held.clone();
            core.input(us(55), &[false, false, true, true, true]);
            // A second pulse while it waits changes nothing.
            assert_eq!(core.run_until(us(60)), None);
            core.input(us(60), &off);
            assert_eq!(core.run_until(us(70)), None);
            core.input(us(70), &[false, false, true, true, true]);
            let mut stops = Vec::new();
            let mut at = 70;
            while at < 200 {
                at = (at + step).min(200);
                while let Some(stop) = core.run_until(us(at)) {
                    stops.push((stop.at, core.drive().to_vec()));
                    core.input(stop.at, &on);
                }
            }
            assert_eq!(stops[0], (us(100), vec![Drive::PullUp; 2]), "step {step}");
            assert_eq!(core.drive()[0], Drive::High, "step {step}: {stops:?}");
            assert_eq!(core.fault(), None);
        }

        // The erase ends before the release.
        let mut core = held.clone();
        assert_eq!(core.run_until(us(120)), None);
        core.input(us(120), &[false, false, true, true, true]);
        let stop = core.run_until(us(130)).expect("the power-on drives");
        assert_eq!(stop.at.as_ps(), us(120).as_ps() + 1);

        let mut core = held.clone();
        core.input(us(55), &[false, false, true, true, true]);
        core.input(us(56), &[false, false, false, false, false]);
        assert_eq!(core.run_until(us(80)), None, "no start without a supply");
        core.input(us(80), &[false, false, true, true, true]);
        let stop = core.run_until(us(130)).expect("the power-on drives");
        assert_eq!(stop.at.as_ps(), us(80).as_ps() + 1);
    }

    /// Starting with `CHIP_PU` low at t = 0 keeps the chip held in reset with all pads Off until
    /// `CHIP_PU` rises, then boots cleanly with `POWERON_RESET`.
    #[test]
    fn chip_pu_starting_low_holds_until_released() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        let mut core = bridge(&[0, 20], &stores);

        core.input(Time::ZERO, &[false, false, true, true, false]);
        let release = core.run_until(Time::from_ps(10_000_000)).expect("release");
        assert_eq!(release.at, Time::from_ps(1));
        assert_eq!(core.drive(), &[Drive::Off, Drive::Off]);
        assert_eq!(core.run_until(Time::from_ps(10_000_000)), None);

        let rise_at = Time::from_ps(10_000_000);
        core.input(rise_at, &[false, false, true, true, true]);
        let restore = core.run_until(Time::from_ps(20_000_000)).expect("restore");
        assert_eq!(restore.at, Time::from_ps(rise_at.as_ps() + 1));
        assert_eq!(core.drive(), &[Drive::PullUp, Drive::PullUp]);
        core.input(restore.at, &[true, true, true, true, true]);
        let mut drove_high = false;
        while core.run_until(Time::from_ps(20_000_000)).is_some() {
            if core.drive()[0] == Drive::High {
                drove_high = true;
                break;
            }
        }
        assert!(drove_high, "chip should boot once CHIP_PU rises");
        assert_eq!(
            core.chip
                .load_word(super::super::RTC_CNTL_RESET_STATE_REG)
                .unwrap()
                & 0x3f,
            1
        );
    }

    /// GPIO0 still low once its power-on pull-up has landed after a `CHIP_PU` release straps the
    /// ROM's download boot, which the model does not run: the run ends 1 ps later, at the app's
    /// entry, with the chip never having run.
    #[test]
    fn chip_pu_release_with_gpio0_low_refuses_download_boot() {
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        let stores = [(IO_MUX + 4, 1 << 12), (GPIO + 0x20, 1), (GPIO + 0x04, 1)];
        let mut core = bridge(&[0, 20], &stores);

        core.input(Time::ZERO, &[false, false, true, true, false]);
        assert_eq!(
            core.run_until(Time::from_ps(1)).map(|s| s.at),
            Some(Time::from_ps(1))
        );
        let rise_at = Time::from_ps(10_000_000);
        assert_eq!(core.run_until(rise_at), None);
        core.input(rise_at, &[false, false, true, true, true]);
        let restore = core.run_until(Time::from_ps(20_000_000)).expect("restore");
        assert_eq!(restore.at, Time::from_ps(rise_at.as_ps() + 1));
        // A button holds GPIO0 low against the pull-up; GPIO20 rises.
        core.input(restore.at, &[false, true, true, true, true]);
        let refused = core.run_until(Time::from_ps(20_000_000)).expect("refusal");
        assert_eq!(refused.at, Time::from_ps(rise_at.as_ps() + 2));
        let Some((
            at,
            mcu::Fault::UnsupportedSetting {
                peripheral,
                setting,
                ..
            },
        )) = core.fault()
        else {
            panic!("expected an unsupported setting, got {:?}", core.fault());
        };
        assert_eq!(at, refused.at);
        assert_eq!(peripheral, "CHIP_PU");
        assert_eq!(setting, mcu::Setting::Register("download_boot"));
        assert_eq!(core.run_until(Time::from_ps(20_000_000)), None);
        assert_eq!(core.drive(), &[Drive::PullUp, Drive::PullUp]);
    }

    /// A chip that follows its load draws the power-off row while `CHIP_PU` holds it in reset,
    /// as ESP32-S3 Series Datasheet v2.2 Table 5-10 measures it with `CHIP_PU` low, and its
    /// running row again from 1 ps after the release, still following its load.
    #[test]
    fn a_chip_held_by_chip_pu_draws_the_power_off_row_and_follows_its_load_after_release() {
        let mut chip = chip(&[2], &[]);
        chip.follow_load();
        let mut core = Bridge::new(chip, vec![2], []);
        core.input(Time::ZERO, &[false, true, true, true]);
        let running = core.load();
        assert_ne!(running, Load::Off.index());

        let fall = Time::from_ps(10_000_000);
        assert_eq!(core.run_until(fall), None);
        core.input(fall, &[false, true, true, false]);
        let held = core
            .run_until(Time::from_ps(20_000_000))
            .expect("held stop");
        assert_eq!(held.at, Time::from_ps(fall.as_ps() + 1));
        assert_eq!(core.load(), Load::Off.index());
        assert!(core.chip.follows_load());

        let rise = Time::from_ps(20_000_000);
        assert_eq!(core.run_until(rise), None);
        core.input(rise, &[false, true, true, true]);
        let released = core
            .run_until(Time::from_ps(30_000_000))
            .expect("release stop");
        assert_eq!(released.at, Time::from_ps(rise.as_ps() + 1));
        assert_eq!(core.load(), running);
        assert!(core.chip.follows_load());
    }

    /// Serial frames completed before a `CHIP_PU` reset stay delivered, firmware sends its banner
    /// again after release, and splitting/rewinding across the reset matches a single batch run.
    #[test]
    fn chip_pu_reset_preserves_serial_and_matches_chunked_rewound_run() {
        const UART0: u32 = 0x6000_0000;
        const GPIO: u32 = 0x6000_4000;
        const IO_MUX: u32 = 0x6000_9000;
        const SYSTEM: u32 = 0x600c_0000;
        let stores = [
            (SYSTEM + 0x18, 0xf9c1_e06f),
            (IO_MUX + 4 + 4 * 43, 1 << 12),
            (GPIO + 0x554 + 4 * 43, 12),
            (UART0 + 0x78, (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25)),
            (UART0 + 0x14, 10),
            (UART0 + 0x48, 256),
            (UART0, b'A' as u32),
        ];
        let build = || bridge(&[43], &stores);
        let fall = Time::from_ps(10_000_000);
        let rise = Time::from_ps(15_000_000);
        let end = Time::from_ps(30_000_000);

        let run_with_splits = |splits: &[Time], rewind_at: Option<Time>| {
            let mut core = build();
            core.input(Time::ZERO, &[true, true, true, true]);
            let mut stops = Vec::new();
            let mut frames = Vec::new();
            let mut checkpoints = vec![Time::ZERO];
            checkpoints.extend_from_slice(splits);
            checkpoints.push(fall);
            checkpoints.push(rise);
            checkpoints.push(end);
            checkpoints.sort();
            checkpoints.dedup();
            let mut saved: Option<(Time, Bridge)> = None;
            let mut i = 1;
            while i < checkpoints.len() {
                let limit = checkpoints[i];
                if rewind_at == Some(limit) && saved.is_none() {
                    saved = Some((checkpoints[i - 1], core.clone()));
                }
                while let Some(stop) = core.run_until(limit) {
                    stops.push((stop.at, core.drive().to_vec()));
                }
                core.deliver(
                    limit,
                    |f| frames.push((f.usart, f.byte, f.start, f.end)),
                    |_| {},
                );
                if limit == fall {
                    core.input(fall, &[true, true, true, false]);
                } else if limit == rise {
                    core.input(rise, &[false, true, true, true]);
                }
                if rewind_at == Some(limit)
                    && let Some((_, snap)) = saved.take()
                {
                    let mut rewound = core.clone();
                    rewound.clone_from(&snap);
                    core = rewound;
                    // Re-run from checkpoints[i - 1] cleanly (drop duplicate stops/frames from the
                    // discarded speculative segment).
                    stops.retain(|(at, _)| *at <= checkpoints[i - 1]);
                    frames.retain(|(_, _, _, end)| *end <= checkpoints[i - 1]);
                    // Run forward without rewinding again.
                    while let Some(stop) = core.run_until(limit) {
                        stops.push((stop.at, core.drive().to_vec()));
                    }
                    core.deliver(
                        limit,
                        |f| frames.push((f.usart, f.byte, f.start, f.end)),
                        |_| {},
                    );
                    if limit == fall {
                        core.input(fall, &[true, true, true, false]);
                    } else if limit == rise {
                        core.input(rise, &[false, true, true, true]);
                    }
                }
                i += 1;
            }
            (stops, frames)
        };

        let batch = run_with_splits(&[], None);
        assert_eq!(
            batch.1.iter().map(|&(_, b, ..)| b).collect::<Vec<_>>(),
            vec![b'A', b'A'],
            "UART0 must send 'A' before CHIP_PU reset and again after restart"
        );
        let splits = [
            Time::from_ps(2_000_000),
            Time::from_ps(9_999_999),
            Time::from_ps(10_000_001),
            Time::from_ps(12_000_000),
            Time::from_ps(15_000_001),
            Time::from_ps(20_000_000),
        ];
        assert_eq!(run_with_splits(&splits, None), batch);
        assert_eq!(run_with_splits(&splits, Some(rise)), batch);
    }

    /// A drive counts from FreeRTOS' first tick on, however briefly it lasts, or once a program
    /// with no FreeRTOS is past its start-up. GPIO9 is driven before the tick alone.
    #[test]
    fn drove_keeps_what_the_program_drove() {
        const ENABLE_W1TS: u32 = 0x6000_4024;
        const ENABLE_W1TC: u32 = 0x6000_4028;
        const TICK_ON: (u32, u32) = (0x6002_3064, 1);
        let ms = |ms: u64| Time::from_ps(ms * 1_000_000_000);
        let run = |stores: &[(u32, u32)], to: Time| {
            let mut bridge = bridge(&[9, 10], stores);
            bridge.input(Time::ZERO, &[false, false, true]);
            while bridge.run_until(to).is_some() {}
            assert_eq!(bridge.drive().contains(&Drive::Low), stores.len() == 1);
            [0, 1].map(|output| bridge.drove(output))
        };
        let brief = [
            (ENABLE_W1TS, 1 << 9),
            (ENABLE_W1TC, 1 << 9),
            TICK_ON,
            (ENABLE_W1TS, 1 << 10),
            (ENABLE_W1TC, 1 << 10),
        ];
        assert_eq!(run(&brief, ms(1)), [false, true]);
        let through = [(ENABLE_W1TS, 1 << 9), TICK_ON, (ENABLE_W1TC, 1 << 9)];
        assert_eq!(run(&through, ms(1)), [true, false]);
        let bare = [(ENABLE_W1TS, 1 << 10)];
        assert_eq!(run(&bare, ms(1)), [false, false]);
        assert_eq!(run(&bare, ms(21)), [false, true]);
    }

    /// The start-up drives GPIO9 and the program GPIO10. After a `CHIP_PU` reset the start-up
    /// runs again, and GPIO9 is still not the program's, and GPIO10 is once it runs.
    #[test]
    fn what_the_start_up_drives_after_a_reset_is_not_the_programs() {
        const ENABLE_W1TS: u32 = 0x6000_4024;
        const ENABLE_W1TC: u32 = 0x6000_4028;
        const TICK_ON: (u32, u32) = (0x6002_3064, 1);
        let ms = |ms: u64| Time::from_ps(ms * 1_000_000_000);
        let stores = [
            (ENABLE_W1TS, 1 << 9),
            (ENABLE_W1TC, 1 << 9),
            TICK_ON,
            (ENABLE_W1TS, 1 << 10),
        ];
        let mut bridge = bridge(&[9, 10], &stores);
        let drove = |bridge: &Bridge| {
            [
                [0, 1].map(|output| bridge.drove(output)),
                [0, 1].map(|output| bridge.drove_since_reset(output)),
            ]
        };
        bridge.input(Time::ZERO, &[false, false, true, true, true]);
        for (to, chip_pu, want) in [
            (1, false, [[false, true], [false, true]]),
            (2, true, [[false, true], [false, false]]),
            (3, true, [[false, true], [false, true]]),
        ] {
            while bridge.run_until(ms(to)).is_some() {}
            assert_eq!(drove(&bridge), want, "at {to} ms");
            bridge.input(ms(to), &[false, false, true, true, chip_pu]);
        }
    }

    /// A reset of the CPUs leaves GPIO10 driven. The program drove it in the run, and since the
    /// reset once it is past its start-up again.
    #[test]
    fn a_drive_held_through_a_reset_of_the_cpus_counts_again_once_the_program_runs() {
        let ms = |ms: u64| Time::from_ps(ms * 1_000_000_000);
        let mut bridge = bridge(&[10], &[(0x6000_4024, 1 << 10)]);
        bridge.input(Time::ZERO, &[false, true]);
        while bridge.run_until(ms(30)).is_some() {}
        assert!(bridge.drove(0) && bridge.drove_since_reset(0));
        bridge.chip.booted = tick(ms(30));
        for (to, since_reset) in [(31, false), (49, false), (50, true)] {
            while bridge.run_until(ms(to)).is_some() {}
            assert!(bridge.drove(0), "at {to} ms");
            assert_eq!(bridge.drove_since_reset(0), since_reset, "at {to} ms");
        }
    }

    /// A program with no FreeRTOS drives GPIO10 from its first instructions and releases it past
    /// its start-up. The drive counts from there on, however the run is cut.
    #[test]
    fn drove_keeps_a_drive_held_through_start_up() {
        const ENABLE_W1TS: u32 = 0x6000_4024;
        // `movi a4, 200`, then 200 times `movi a5, 2047` and 2047 times `addi a5, a5, -1` and
        // `bnez a5`, with `addi a4, a4, -1` and `bnez a4`. Then `s32i a3, a2, 4`, the store to
        // `GPIO_ENABLE_W1TC`, and `j .`.
        let tail = [
            0x42, 0xa0, 0xc8, 0x52, 0xa7, 0xff, 0x52, 0xc5, 0xff, 0x56, 0x95, 0xff, 0x42, 0xc4,
            0xff, 0x56, 0x04, 0xff, 0x32, 0x62, 0x01, 0x06, 0xff, 0xff,
        ];
        let start = || {
            let chip = chip_with_tail(&[10], &[], &[(ENABLE_W1TS, 1 << 10)], &tail);
            let mut bridge = Bridge::new(chip, vec![10], []);
            bridge.input(Time::ZERO, &[false, true]);
            bridge
        };
        let end = Time::from_ps(100_000_000_000);
        let mut whole = start();
        let mut last = Time::ZERO;
        while let Some(stop) = whole.run_until(end) {
            last = stop.at;
        }
        assert_eq!(whole.drive(), [Drive::Off]);
        assert!(last.as_ps() > START_UP, "released at {last:?}");
        assert!(whole.drove(0));
        let mut cut = start();
        for ms in 1..=100 {
            let to = Time::from_ps(ms * 1_000_000_000);
            while cut.run_until(to).is_some() {}
            assert_eq!(cut.drove(0), to.as_ps() >= START_UP, "at {ms} ms");
        }
    }
}
