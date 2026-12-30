//! The ATmega328P on the `orbe-mcu` contract. Its port pins become the image and the watches
//! around [`Timeline`], in package order, and its oscillator converts between picoseconds and
//! cycles. What the firmware reached that the model does not run becomes the contract's fault
//! and notes. A host that arms [`Bridge::hold_spi`] takes each SPI master burst as one `Spi`
//! record.

use std::ops::Range;
use std::sync::Arc;

use orbe_mcu::{
    BangClock, Caller, Doing, Fault, Frame, I2cPhase, I2cWatches, Mcu, Note, Pc, Phase, Place,
    Sent, SentKind, Setting, SpiPins, Unsupported,
};
use orbe_model::{Cs, Drive, Lanes, Miso, Quantity, Readings, Spi, SpiPhase, Stop, Time};

use crate::{
    Bootloader, Channel, Cpu, FuseBytes, I2cNote, PinDrive, Port, Refused, SpiBurst, Timeline,
};

/// What a pin of the kind is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pad {
    /// `P<port><bit>`, which the chip drives and reads.
    Port(Port, u8),
    /// `ADC6` or `ADC7`, an input of the ADC alone, with no port behind it (§1.1.9).
    Adc(u8),
    /// `PB6` or `PB7`, which the crystal holds.
    Xtal,
    Vcc,
    /// Pin 8, the digital ground.
    Gnd,
    Avcc,
    Aref,
    /// Pin 22, the analog ground.
    Agnd,
}

/// What each pin of the kind is: the 28-pin DIP's, pin 1 first, then `ADC6` and `ADC7`, which the
/// TQFP has and the DIP does not. Pin 1 is `PC6`, which is `RESET` while the fuses keep it so.
pub const PACKAGE: [Pad; 30] = [
    Pad::Port(Port::C, 6),
    Pad::Port(Port::D, 0),
    Pad::Port(Port::D, 1),
    Pad::Port(Port::D, 2),
    Pad::Port(Port::D, 3),
    Pad::Port(Port::D, 4),
    Pad::Vcc,
    Pad::Gnd,
    Pad::Xtal,
    Pad::Xtal,
    Pad::Port(Port::D, 5),
    Pad::Port(Port::D, 6),
    Pad::Port(Port::D, 7),
    Pad::Port(Port::B, 0),
    Pad::Port(Port::B, 1),
    Pad::Port(Port::B, 2),
    Pad::Port(Port::B, 3),
    Pad::Port(Port::B, 4),
    Pad::Port(Port::B, 5),
    Pad::Avcc,
    Pad::Aref,
    Pad::Agnd,
    Pad::Port(Port::C, 0),
    Pad::Port(Port::C, 1),
    Pad::Port(Port::C, 2),
    Pad::Port(Port::C, 3),
    Pad::Port(Port::C, 4),
    Pad::Port(Port::C, 5),
    Pad::Adc(6),
    Pad::Adc(7),
];

/// The package index of each port pin, in package order. The image and the watches follow
/// this order.
pub const PORT_PINS: [usize; 21] = {
    let mut pins = [0; 21];
    let (mut k, mut n) = (0, 0);
    while k < PACKAGE.len() {
        if let Pad::Port(..) = PACKAGE[k] {
            pins[n] = k;
            n += 1;
        }
        k += 1;
    }
    assert!(n == pins.len());
    pins
};

/// The name of each of [`PORT_PINS`].
const NAMES: [&str; PORT_PINS.len()] = [
    "PC6", "PD0", "PD1", "PD2", "PD3", "PD4", "PD5", "PD6", "PD7", "PB0", "PB1", "PB2", "PB3",
    "PB4", "PB5", "PC0", "PC1", "PC2", "PC3", "PC4", "PC5",
];

/// The SPI master's `SCK`, `MOSI` and `MISO`.
const SCK: Pad = Pad::Port(Port::B, 5);
const MOSI: Pad = Pad::Port(Port::B, 3);
const MISO: Pad = Pad::Port(Port::B, 4);

/// The output of `SS`, which the SPI master needs held (DS40002061B §19.3.2): as an input, a low
/// level on it clears `MSTR`. So `SPI.begin()` takes it high and then turns the master on, used
/// or not.
const SS: usize = 11;
const _: () = assert!(DIE[SS] == Port::B.pin_id(2));

/// The die's id for each of [`PORT_PINS`].
const DIE: [u32; PORT_PINS.len()] = {
    let mut die = [0; PORT_PINS.len()];
    let mut n = 0;
    while n < die.len() {
        if let Pad::Port(port, bit) = PACKAGE[PORT_PINS[n]] {
            die[n] = port.pin_id(bit);
        }
        n += 1;
    }
    die
};

/// The output of the die's pin `pin`.
fn output_of(pin: u32) -> usize {
    DIE.iter().position(|&die| die == pin).expect("a port pin")
}

/// The output and watch index of port pin `pad`.
pub fn port_index(pad: Pad) -> usize {
    PORT_PINS
        .iter()
        .position(|&k| PACKAGE[k] == pad)
        .expect("a port pin")
}

/// An ATmega328P on its crystal.
#[derive(Debug)]
pub struct Bridge {
    timeline: Timeline,
    clock_hz: u64,
    image: [Drive; PORT_PINS.len()],
    /// The levels it last took, in watch order. Empty before the power-on input.
    levels: Vec<bool>,
    /// How many TWI phases `deliver` has taken, which numbers the next one.
    phases: u64,
    /// When the chip stopped on its refusal, once a stop has given it.
    refused: Option<Time>,
    /// Whether [`Bridge::hold_spi`] armed its SPI master, and [`Bridge::hold_i2c`] its TWI.
    held: [bool; 2],
    /// The watches the host added for the I2C bus.
    i2c_watches: Arc<I2cWatches>,
    /// The outputs whose drive takes the I2C bus to its pins for good, one bit each.
    inputs: u32,
    /// The SPI record it last handed over reads, and has no answer yet.
    awaits_miso: bool,
    /// What the sketch drove in the whole run.
    drove: Drove,
    /// What it drove since the last reset, up to the last stop.
    since_reset: Drove,
    /// Whether the sketch ran the TWI at any point in the run.
    ran_i2c: bool,
    /// [`Cpu::sketch_from`] at the last stop, which tells one run of the sketch from the next.
    sketch_from: Option<u64>,
}

/// What the sketch drove over some time.
#[derive(Clone, Copy, Debug, Default)]
struct Drove {
    /// Bit `k` is output `k`, driven high or low at some stop.
    pins: u32,
    /// The level it last drove `SS` to.
    ss: Option<Drive>,
    /// The SPI ran as master at some stop.
    master: bool,
    /// It took `SS` from one level to the other, or low while the SPI did not run as master, so
    /// the pin does more than hold the master on.
    ss_used: bool,
}

impl Drove {
    /// Adds the drives `image` of the outputs, with the SPI running as `master` or not.
    fn note(&mut self, image: &[Drive], master: bool) {
        for (k, drive) in image.iter().enumerate() {
            self.pins |= u32::from(matches!(drive, Drive::High | Drive::Low)) << k;
        }
        self.master |= master;
        let ss = image[SS];
        if matches!(ss, Drive::High | Drive::Low) && self.ss != Some(ss) {
            self.ss_used |= self.ss.is_some() || ss == Drive::Low && !master;
            self.ss = Some(ss);
        }
    }

    /// Whether it drove `output`, and not only as the `SS` that the SPI, a `master` now or
    /// before, needs held.
    fn has(&self, output: usize, master: bool) -> bool {
        let held = output == SS && (self.master || master) && !self.ss_used;
        self.pins >> output & 1 == 1 && !held
    }
}

clone_fields!(Bridge {
    timeline,
    clock_hz,
    image,
    levels,
    phases,
    refused,
    held,
    i2c_watches,
    inputs,
    awaits_miso,
    drove,
    since_reset,
    ran_i2c,
    sketch_from
});

impl Bridge {
    /// The chip on a `clock_hz` crystal, with `fuses` programmed, `bootloader` in its boot section
    /// and `flash` from address 0, at its first instruction at 0 ps. [`Bridge::power_on`] starts
    /// it at power-on instead.
    pub fn new(clock_hz: u32, fuses: FuseBytes, bootloader: Bootloader, flash: &[u8]) -> Bridge {
        let mut cpu = Cpu::new();
        cpu.set_clock_hz(clock_hz);
        cpu.set_fuses(fuses.low, fuses.high, fuses.extended);
        cpu.set_bootloader(bootloader);
        // Unprogrammed flash bytes read as 0xFF (word 0xFFFF, outside §37's instruction set),
        // so fetches past the loaded image or into Optiboot's unloaded boot section refuse
        // instead of wrapping around as silent NOPs.
        let mut image = vec![0xFF; crate::FLASH_BYTES];
        let len = flash.len().min(crate::FLASH_BYTES);
        image[..len].copy_from_slice(&flash[..len]);
        cpu.load_flash(&image);
        let mut bridge = Bridge {
            timeline: Timeline::new(cpu),
            clock_hz: u64::from(clock_hz),
            image: [Drive::Off; PORT_PINS.len()],
            levels: Vec::new(),
            phases: 0,
            refused: None,
            held: [false; 2],
            i2c_watches: Arc::default(),
            inputs: 0,
            awaits_miso: false,
            drove: Drove::default(),
            since_reset: Drove::default(),
            ran_i2c: false,
            sketch_from: None,
        };
        bridge.refresh();
        bridge
    }

    /// Supply rises at 0 ps: the chip is held in reset from there, so the operating point at
    /// t = 0 sees its reset current, and the first instruction runs after the start from reset
    /// the fuses select and the bootloader's way to the sketch, as [`Cpu::power_on`] says.
    /// Called before the first run.
    pub fn power_on(&mut self) {
        self.timeline.power_on();
        self.refresh();
    }

    pub fn cpu(&self) -> &Cpu {
        self.timeline.cpu()
    }

    /// Takes each SPI master byte as part of a record, with `SCK` and `MOSI` held, for a host
    /// that knows every part on them is a target that reads a record. `cs` holds the output of
    /// each pin whose low selects a target, and `tied` says a target's `CS` is tied, so no pin
    /// of the chip selects it. A burst is the bytes from the first after a drive change, while
    /// one of them stays low, or while none is on a bus with a tied target, to the next drive
    /// change, or to [`crate::SPI_IDLE_MS`] after its last byte when no byte follows by then,
    /// and the record ends there. A burst no pin selects names no `CS` and is never released.
    /// `reads` holds the output of each pin of `cs` whose target answers on `MISO`. Each byte under
    /// one is a record of its own that reads, and ends at its `SPIF`.
    /// See [`Cpu::hold_spi`] for the bytes that still go on the edges.
    pub fn hold_spi(&mut self, cs: &[usize], tied: bool, reads: &[usize]) {
        let pins: Vec<u32> = cs.iter().map(|&output| DIE[output]).collect();
        let reads = reads
            .iter()
            .fold(0, |bits, &output| bits | 1 << DIE[output]);
        self.timeline.hold_spi(&pins, tied, reads);
        self.held[0] = true;
    }

    /// Takes each SPI master byte as part of a record, as [`Bridge::hold_spi`] does, for a host
    /// that knows every part on `SCK` and `MOSI` is a shift register that takes each clock
    /// whatever its `CS` reads, as a MAX7219 does. `latch` holds the output of each pin on such
    /// a `CS`, which latches what the register holds as it rises. A burst while one of them is
    /// low names it as its `CS`, and every other burst names none. A store that moves a latch
    /// pin while a held byte shifts ends the run, as [`Cpu::hold_shift_spi`] says. `draws` says
    /// whether `SCK` and `MOSI` each feed a load that draws from the chip's supply at one level,
    /// whose share of each held byte [`Mcu::held_shares`] then gives.
    pub fn hold_shift_spi(&mut self, latch: &[usize], draws: [bool; 2]) {
        let pins: Vec<u32> = latch.iter().map(|&output| DIE[output]).collect();
        self.timeline.hold_shift_spi(&pins, draws);
        self.held[0] = true;
    }

    /// Whether [`Bridge::hold_spi`] or [`Bridge::hold_shift_spi`] armed its SPI master.
    pub fn holds_spi(&self) -> bool {
        self.held[0]
    }

    /// Whether the SPI master armed by [`Bridge::hold_spi`] or [`Bridge::hold_shift_spi`] drives
    /// `SCK` and `MOSI` now, so its bytes go as records. With `SPE` or `MSTR` clear they are
    /// plain port pins, which a sketch can toggle by hand, and move as ever.
    pub fn runs_spi_records(&self) -> bool {
        self.held[0] && self.timeline.cpu().spi_drives_pins()
    }

    /// Takes the bits the firmware shifts out by toggling port pins as records, for a host that
    /// knows every part on the outputs `clock` and `data` is a shift register that takes a bit
    /// at each rise of the clock, whatever its latch reads, as a 74HC595 and a MAX7219 do.
    /// `latch` holds the output of each pin on such a latch, as for [`Bridge::hold_shift_spi`].
    /// A store that moves either pin between high and low while both are port outputs moves
    /// nothing the host sees, and the bits it shifts go as one burst at the next drive change
    /// or once the bus sits idle, as [`crate::Timeline::hold_bang`] says. `slots` gives the
    /// index in [`Mcu::held_shares`] of the share of a load on each pin that draws from the
    /// chip's supply at one level, such as a board's LED.
    pub fn hold_bang(
        &mut self,
        [clock, data]: [usize; 2],
        latch: &[usize],
        slots: [Option<usize>; 2],
    ) {
        let pins: Vec<u32> = latch.iter().map(|&output| DIE[output]).collect();
        self.timeline
            .hold_bang([DIE[clock], DIE[data]], &pins, slots);
    }

    /// The outputs of the clock and data pins of each bus [`Bridge::hold_bang`] armed.
    pub fn holds_bang(&self) -> Vec<[usize; 2]> {
        (self.timeline.bang_held().into_iter())
            .map(|pins| pins.map(output_of))
            .collect()
    }

    /// The outputs of the clock and data pins of each bus [`Bridge::hold_bang`] armed that runs
    /// as records now, as far as the core has run: its port drives both pins, and no peripheral
    /// such as the SPI master drives either.
    pub fn bang_running(&self) -> Vec<[usize; 2]> {
        (self.timeline.bang_running().into_iter())
            .map(|pins| pins.map(output_of))
            .collect()
    }

    /// Whether [`Bridge::hold_i2c`] armed its TWI.
    pub fn holds_i2c(&self) -> bool {
        self.held[1]
    }

    /// Whether the TWI armed by [`Bridge::hold_i2c`] runs its bus as records now. With `TWEN` clear
    /// `SCL` and `SDA` are plain port pins, and after a transfer that was cut off the bus runs on
    /// its pins until the next START finds both lines high.
    pub fn runs_i2c_records(&self) -> bool {
        self.held[1] && self.timeline.cpu().runs_i2c_records()
    }

    /// Arms the TWI to run its bus as records, held to `hold`, as [`Cpu::hold_i2c`] says.
    pub fn hold_i2c(&mut self, hold: orbe_mcu::I2cHold) {
        self.timeline.hold_i2c(Some(hold));
        self.held[1] = true;
    }

    /// Has the TWI [`Bridge::hold_i2c`] armed stop where the lows [`Mcu::i2c_low_spans`] gives
    /// start, at each START.
    pub fn mark_i2c_starts(&mut self) {
        self.timeline.i2c_records_mut().marks_start = true;
    }

    /// Has the TWI [`Bridge::hold_i2c`] armed run its bus on its pins while the lines' pull-ups have
    /// no supply, in each of `moves`, around a move of a switch that may change a supply, and from
    /// the first drive of an output of `inputs` on. A target that `watches` says is off lets go.
    pub fn watch_i2c_supply(
        &mut self,
        watches: I2cWatches,
        moves: &[Range<Time>],
        inputs: &[usize],
    ) {
        self.inputs = inputs.iter().fold(0, |bits, &output| bits | 1 << output);
        let cycles = |moves: &Range<Time>| self.cycle(moves.start)..self.cycle(moves.end);
        self.timeline.i2c_records_mut().moves = moves.iter().map(cycles).collect();
        self.i2c_watches = Arc::new(watches);
    }

    /// Keeps the bus on its pads through `window` too, around a move a person makes.
    pub fn i2c_supply_moves(&mut self, window: &Range<Time>) {
        let window = self.cycle(window.start)..self.cycle(window.end);
        let moves = &mut self.timeline.i2c_records_mut().moves;
        let ahead = moves.iter().filter(|other| other.end > window.start);
        *moves = ahead.cloned().chain([window.clone()]).collect();
    }

    /// The outputs of the TWI's `SCL` and `SDA`.
    pub fn twi_outputs() -> [usize; 2] {
        [
            port_index(Pad::Port(Port::C, 5)),
            port_index(Pad::Port(Port::C, 4)),
        ]
    }

    /// The outputs of the SPI master's `SCK`, `MOSI` and `MISO`.
    pub fn spi_outputs() -> [usize; 3] {
        [port_index(SCK), port_index(MOSI), port_index(MISO)]
    }

    /// A burst as a record. A bit-banged one names its clock and data pins and no `MISO`, and
    /// carries the bits before its first whole byte as one phase.
    fn record(&self, burst: SpiBurst) -> Sent {
        let cs = burst.cs.map(output_of);
        let [spi_sclk, mosi, miso] = Self::spi_outputs();
        let (peripheral, sclk, data) = match burst.bang {
            Some(pins) => ("GPIO", output_of(pins[0]), [Some(output_of(pins[1])), None]),
            None => ("SPI", spi_sclk, [Some(mosi), Some(miso)]),
        };
        let clock_hz = self.clock_hz * 8 / burst.byte_cycles.max(1);
        let phases = (burst.lead.into_iter())
            .map(|(bits, value)| SpiPhase {
                bits,
                lanes: Lanes::One,
                value: u32::from(value),
            })
            .collect();
        Sent {
            start: self.time(burst.start),
            end: self.time(burst.end),
            peripheral,
            pin: NAMES[cs.unwrap_or(sclk)],
            kind: SentKind::Spi {
                spi: Spi {
                    phases,
                    lanes: Lanes::One,
                    data: burst.data.into(),
                    clock_hz: u32::try_from(clock_hz).expect("SCK below the crystal"),
                    cs: if burst.released {
                        Cs::Released
                    } else {
                        Cs::Held
                    },
                    miso: if burst.reads {
                        Miso::Duplex
                    } else {
                        Miso::None
                    },
                },
                pins: SpiPins {
                    cs,
                    sclk: Some(sclk),
                    data: [data[0], data[1], None, None],
                },
                bang: burst.bang.map(|_| BangClock {
                    gap: burst.gap.map(|cycles| self.time(cycles)),
                    shown_rise: burst.shown_rise,
                }),
            },
        }
    }

    /// The mean of shares that start at `level` and change at each of `changes`, from `from`
    /// to `to`, or the share in force at `from` when `to` is not past it.
    fn mean_share(
        &self,
        mut level: [f64; 2],
        changes: &[(u64, [f64; 2])],
        from: Time,
        to: Time,
    ) -> [f64; 2] {
        let changes = changes
            .iter()
            .map(|&(cycle, shares)| (self.time(cycle), shares));
        if to <= from {
            return changes
                .take_while(|&(at, _)| at <= from)
                .last()
                .map_or(level, |(_, shares)| shares);
        }
        let mut sum = [0.0; 2];
        let mut since = from;
        for (at, shares) in changes {
            if at >= to {
                break;
            }
            if at > from {
                let span = (at.as_ps() - since.as_ps()) as f64;
                sum = [sum[0] + level[0] * span, sum[1] + level[1] * span];
                since = at;
            }
            level = shares;
        }
        let span = (to.as_ps() - since.as_ps()) as f64;
        let whole = (to.as_ps() - from.as_ps()) as f64;
        [
            (sum[0] + level[0] * span) / whole,
            (sum[1] + level[1] * span) / whole,
        ]
    }

    /// The last oscillator cycle at or before `at`.
    fn cycle(&self, at: Time) -> u64 {
        u64::try_from(u128::from(at.as_ps()) * u128::from(self.clock_hz) / 1_000_000_000_000)
            .expect("an oscillator cycle count fits in u64")
    }

    /// The first picosecond at or after oscillator cycle `cycle`.
    fn time(&self, cycle: u64) -> Time {
        let at = (u128::from(cycle) * 1_000_000_000_000).div_ceil(u128::from(self.clock_hz));
        Time::from_ps(u64::try_from(at).expect("a cycle inside the run"))
    }

    fn refresh(&mut self) {
        let drives = self.timeline.drives();
        for (drive, &pin) in self.image.iter_mut().zip(&DIE) {
            *drive = match drives[pin as usize] {
                PinDrive::High => Drive::High,
                PinDrive::Low => Drive::Low,
                PinDrive::PullUp => Drive::PullUp,
                PinDrive::Off => Drive::Off,
            };
        }
        let driven = |(k, drive): (usize, &Drive)| {
            self.inputs >> k & 1 == 1 && matches!(drive, Drive::High | Drive::Low)
        };
        if self.image.iter().enumerate().any(driven) {
            self.inputs = 0;
            self.timeline.i2c_records_mut().moves = std::iter::once(0..u64::MAX).collect();
        }
        self.note_drives();
    }

    /// Adds the drives now to what the sketch drove, unless a reset or the bootloader has the
    /// chip.
    fn note_drives(&mut self) {
        let from = self.cpu().sketch_from();
        if from != self.sketch_from {
            self.sketch_from = from;
            self.since_reset = Drove::default();
        }
        if from.is_some() {
            let master = self.cpu().spi_drives_pins();
            self.drove.note(&self.image, master);
            self.since_reset.note(&self.image, master);
            self.ran_i2c |= self.cpu().twi().ran();
        }
    }
}

impl Mcu for Bridge {
    const USARTS: &'static [&'static str] = &["USART0"];
    const TWI: bool = true;
    const SENDS: bool = true;
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];

    #[inline]
    fn run_until(&mut self, limit: Time) -> Option<Stop> {
        let halt = self.timeline.run_until(self.cycle(limit))?;
        self.refresh();
        if halt.refused {
            self.refused = Some(self.time(halt.at));
        }
        Some(Stop {
            at: self.time(halt.at),
            sample: halt.sample,
            record: halt.record,
        })
    }

    #[inline]
    fn drive(&self) -> &[Drive] {
        &self.image
    }

    /// 1 while `VCC` is under `VPOT` or the brown-out window or `RESET` is low, from the cycle
    /// the timeline stops at for it, and 0 while it runs.
    fn load(&self) -> u8 {
        u8::from(self.timeline.held())
    }

    fn i2c_open(&self) -> bool {
        self.timeline.cpu().twi().open()
    }

    fn i2c_low_spans(&self, from: Time, to: Time) -> [Vec<(Time, Time)>; 2] {
        let (levels, edges) = self.timeline.i2c_lines();
        [true, false].map(|scl| {
            let on = || edges.iter().filter(|edge| edge.scl == scl);
            // Each edge is a change, so the first one tells the level before it.
            let mut high = (on().next()).map_or(levels[usize::from(!scl)], |edge| !edge.high);
            let (mut since, mut spans) = (from, Vec::new());
            for edge in on() {
                let at = Time::from_ps(self.time(edge.cycle).as_ps() + edge.after_ps);
                if at >= to {
                    break;
                }
                let at = at.max(since);
                if !high && at > since {
                    spans.push((since, at));
                }
                (high, since) = (edge.high, at);
            }
            if !high {
                spans.push((since, Time::from_ps(u64::MAX)));
            }
            spans
        })
    }

    fn started(&self) -> bool {
        self.cpu().started()
    }

    fn drove(&self, output: usize) -> bool {
        // Turning the master on moves no pin, so it may be on only since the last stop.
        self.drove.has(output, self.cpu().spi_drives_pins())
    }

    fn drove_since_reset(&self, output: usize) -> bool {
        self.since_reset.has(output, self.cpu().spi_drives_pins())
    }

    fn i2c_buses(&self) -> Vec<[usize; 2]> {
        if self.ran_i2c || self.cpu().twi().ran() {
            vec![Self::twi_outputs()]
        } else {
            Vec::new()
        }
    }

    fn held_shares(&self, from: Time, to: Time) -> [f64; 2] {
        let [spi, bang] = [self.timeline.shares(), self.timeline.bang_shares()]
            .map(|(level, changes)| self.mean_share(level, changes, from, to));
        [spi[0] + bang[0], spi[1] + bang[1]]
    }

    fn forget_held_shares(&mut self, through: Time) {
        self.timeline.forget_shares(self.cycle(through));
    }

    fn runs_held(&self) -> bool {
        self.runs_spi_records() || self.timeline.bang_draws_running()
    }

    /// The port pins' levels in [`PORT_PINS`] order, then `VCC` above the brown-out window
    /// when the fuses enable it, then `VCC` above `VPOT`. Each comes after the pins, so a
    /// `RESET` that reads low because `VCC` fell to 0 V is already low when the power-on reset
    /// clears its flag.
    fn input(&mut self, at: Time, levels: &[bool]) {
        let inside = self.time(self.cycle(at)) < at;
        let brown_out = self.cpu().brown_out_window().is_some();
        for (k, &level) in levels.iter().enumerate() {
            if self.levels.get(k) == Some(&level) {
                continue;
            }
            match DIE.get(k) {
                _ if self.i2c_watches.fed == Some(k) => self.timeline.i2c_records_mut().fed = level,
                Some(&pin) => self.timeline.set_pad_inside(pin, level, inside),
                None if brown_out && k == DIE.len() => self.timeline.set_brown_out(!level),
                None if k == DIE.len() + usize::from(brown_out) => {
                    self.timeline.set_power_on_reset(!level);
                }
                None => {}
            }
        }
        if !self.levels.is_empty() {
            for address in self.i2c_watches.lost(&self.levels, levels) {
                if self.timeline.lose_i2c_target(address) {
                    let sda = DIE[Bridge::twi_outputs()[1]];
                    self.timeline.set_pad_inside(sda, false, inside);
                    self.timeline.set_pad_inside(sda, true, inside);
                }
            }
        }
        self.levels = levels.to_vec();
    }

    /// A port pin is read while its drive is off once the firmware loads its port's `PINx`,
    /// which holds all eight, or while its `INTn` or `PCINTn` interrupt is enabled.
    fn read(&self, output: usize) -> Option<Time> {
        let pin = *DIE.get(output)?;
        self.cpu().pin_read_at(pin).map(|cycle| self.time(cycle))
    }

    fn reads_asked(&mut self, outputs: &[usize]) {
        let pins = (outputs.iter()).filter_map(|&output| DIE.get(output));
        self.timeline
            .ask_reads(pins.fold(0, |pins, &pin| pins | 1 << pin));
    }

    fn sampling(&self) -> u32 {
        self.timeline.sampling()
    }

    /// ADC0 to ADC7, `AVCC`, and `AREF`, each against the analog GND. The §24.8 sensor reads
    /// the world's temperature when the scene declares one, and its 25 °C default when not.
    fn sample(&mut self, _at: Time, volts: &[f64], world: &Readings) {
        if let Some(celsius) = world.get(Quantity::Temperature) {
            self.timeline.set_temperature_c(celsius as f32);
        }
        let v = |k: usize| volts[k] as f32;
        self.timeline.sample(std::array::from_fn(v), v(8), v(9));
    }

    /// Takes the frames whose stop bit ended on a cycle at or before `through`'s last, which is
    /// the same as that cycle's first picosecond being at or before `through`, and the TWI
    /// phases that ended by then. Drops every SPI byte, which no output reads.
    fn deliver(&mut self, through: Time, mut sent: impl FnMut(Frame), mut saw: impl FnMut(Phase)) {
        let through = self.cycle(through);
        while let Some(frame) = self.timeline.take_sent(through) {
            sent(Frame {
                usart: frame.usart,
                byte: frame.byte,
                start: self.time(frame.start),
                end: self.time(frame.end),
            });
        }
        for channel in [Channel::Spi, Channel::SpiHostMaster] {
            while self.timeline.take(channel).is_some() {}
        }
        while let Some(stamp) = self.timeline.take_i2c_through(through) {
            let phase = match stamp.note {
                I2cNote::Start { repeated: false } => I2cPhase::Start,
                I2cNote::Start { repeated: true } => I2cPhase::RepeatedStart,
                I2cNote::Address { addr, read, ack } => I2cPhase::Address {
                    address: addr,
                    read,
                    ack,
                },
                I2cNote::Data { byte, write, ack } => I2cPhase::Data {
                    byte,
                    read: !write,
                    ack,
                },
                I2cNote::Stop => I2cPhase::Stop,
                I2cNote::ArbitrationLost => I2cPhase::ArbitrationLost,
                I2cNote::BusError => I2cPhase::BusError,
            };
            saw(Phase {
                phase,
                start: self.time(stamp.start),
                end: self.time(stamp.at),
                count: self.phases,
            });
            self.phases += 1;
        }
    }

    /// The SPI burst that ended at the last stop, as one record, and the TWI's records that
    /// ended there.
    fn take_sent(&mut self, mut sent: impl FnMut(Sent)) {
        if let Some(burst) = self.timeline.take_burst() {
            self.awaits_miso = burst.reads;
            sent(self.record(burst));
        }
        for burst in self.timeline.take_bang_bursts() {
            sent(self.record(burst));
        }
        let [scl, sda] = Self::twi_outputs();
        let ended = self.timeline.i2c_records().iter();
        for out in ended.filter(|out| !out.ops.is_empty()) {
            let at = self.time(out.end);
            sent(Sent {
                start: at,
                end: at,
                peripheral: "TWI",
                pin: NAMES[scl],
                kind: SentKind::I2c {
                    i2c: orbe_mcu::I2cSent {
                        ops: out.ops.clone(),
                        edges: (out.edges.iter())
                            .map(|edge| orbe_mcu::I2cEdge {
                                at: Time::from_ps(self.time(edge.cycle).as_ps() + edge.after_ps),
                                scl: edge.scl,
                                high: edge.high,
                            })
                            .collect(),
                    },
                    scl,
                    sda,
                },
            });
        }
    }

    /// The targets' answer, one byte, to the SPI master's record that reads, or to the TWI's. At a
    /// stop with both the SPI master's comes first, as [`Mcu::take_sent`] gave it first.
    fn answered(&mut self, _at: Time, miso: &[u8]) {
        if std::mem::take(&mut self.awaits_miso) {
            self.timeline.spi_answered(miso[0]);
        } else {
            self.timeline.i2c_answered(miso[0]);
        }
    }

    /// The instruction or setting the chip refused, from the stop that gave it. The checks
    /// and their datasheet reasons are in the bus and the CPU.
    fn fault(&self) -> Option<(Time, Fault)> {
        let at = self.refused?;
        let refusal = self.cpu().refusal()?;
        let pc = Pc {
            pc: u32::from(refusal.pc) * 2,
            core: 0,
        };
        let setting = |peripheral, setting| Fault::UnsupportedSetting {
            peripheral,
            setting,
            pc,
        };
        let fault = match refusal.what {
            Refused::Instruction(op) => Fault::UnsupportedInstruction {
                op,
                reason: Unsupported::Op,
                pc,
            },
            Refused::Setting {
                peripheral,
                setting: name,
            } => setting(peripheral, Setting::Register(name)),
            Refused::Interrupt { peripheral } => setting(peripheral, Setting::Interrupt),
            Refused::Sleep => setting("CPU", Setting::Sleep),
            Refused::Unsimulated { peripheral, what } => {
                setting(peripheral, Setting::Unsimulated(what))
            }
        };
        Some((at, fault))
    }

    fn places(&self, mut saw: impl FnMut(Place)) {
        let cpu = self.cpu();
        if cpu.is_held_in_reset() {
            return;
        }
        if cpu.sketch_from().is_none() {
            return saw(Place::starting_up(0));
        }
        let caller = |(returns, called)| Caller { returns, called };
        saw(Place {
            cpu: 0,
            doing: match cpu.is_sleeping() {
                true => Doing::Sleeps,
                false => Doing::Runs,
            },
            pc: u32::from(cpu.pc()) * 2,
            callers: cpu.callers().into_iter().map(caller).collect(),
        });
    }

    /// Each register the firmware reached by `through` that the model keeps without running
    /// what it does, once per run, and the first store with the stack run out of RAM. A stack
    /// that went on under RAM is told as that alone.
    fn notes(&self, through: Time) -> Vec<(Time, Note)> {
        let pc = |pc: u16| Pc {
            pc: u32::from(pc) * 2,
            core: 0,
        };
        let registers = self.cpu().noted().iter().map(|noted| {
            let note = Note::UnmodeledRegister {
                address: u32::from(noted.what.address()),
                register: noted.what.register().to_string(),
                pc: pc(noted.pc),
                write: noted.write,
                kept: true,
            };
            (noted.at, note)
        });
        let shown =
            |at: u64| self.time(at) <= through && self.cpu().refusal().is_none_or(|r| at <= r.at);
        let sram = self.cpu().stack_overflow().filter(|store| shown(store.at));
        let stack = sram.or(self.cpu().data_overwritten()).map(|store| {
            let (sp, pc) = (u32::from(store.sp), pc(store.pc));
            let note = match sram {
                Some(_) => Note::StackOverflow { sp, pc },
                None => Note::DataOverwritten { sp, pc },
            };
            (store.at, note)
        });
        let mut notes: Vec<(u64, Note)> = registers
            .chain(stack)
            .filter(|(at, _)| shown(*at))
            .collect();
        notes.sort_by_key(|(at, _)| *at);
        notes
            .into_iter()
            .map(|(at, note)| (self.time(at), note))
            .collect()
    }
}
