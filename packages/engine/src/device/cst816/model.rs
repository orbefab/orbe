//! The CST816 touch controller as a device: its register file, `INT` and `RST`. The host's I2C
//! engine runs `SCL` and `SDA` and hands this device each transfer's bytes.
//!
//! A touch is an event. The drives do not change then. `INT` falls 1 ps later and stays low for
//! `IrqPluseWidth` (`0xED`) times 0.1 ms, 1 ms by default (Hynitron "CST816S register
//! declaration", `IrqPluseWidth @0xED`: unit 0.1 ms, range 1 to 200, default 10).
//!
//! [`cst9217`] is the CST9217, which shares [`finger`].

#[path = "cst9217.rs"]
pub mod cst9217;
#[path = "finger.rs"]
mod finger;

use finger::{IntPulse, Point};
use orbe_model::{
    Ack, Cx, Device, Dir, Drives, Error, Event, I2cTarget, Levels, Params, State, Stop, Time,
};

/// Watch order: SCL, SDA, INT, RST.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_INT: usize = 2;
pub const WATCH_RST: usize = 3;

/// It drives one output of its own, `INT`.
pub const OUTPUTS: usize = 1;

/// Register addresses 0x01 to 0x06 and 0xA7. The layout the open drivers read, with no
/// datasheet in hand.
pub const REG_GESTURE: usize = 0x01;
pub const REG_FINGERS: usize = 0x02;
pub const REG_X_HIGH: usize = 0x03;
pub const REG_X_LOW: usize = 0x04;
pub const REG_Y_HIGH: usize = 0x05;
pub const REG_Y_LOW: usize = 0x06;
pub const REG_CHIP: usize = 0xA7;
/// `IrqPluseWidth`: interrupt low-pulse width in 0.1 ms steps, range 1 to 200, default 10 (1 ms)
/// (Hynitron "CST816S register declaration", `IrqPluseWidth @0xED`).
pub const REG_IRQ_PULSE_WIDTH: usize = 0xED;
pub const DEFAULT_IRQ_PULSE_WIDTH: u8 = 10;
pub const IRQ_PULSE_MIN: u8 = 1;
pub const IRQ_PULSE_MAX: u8 = 200;
pub const IRQ_PULSE_UNIT_PS: u64 = 100_000_000;

/// The byte those drivers expect at [`REG_CHIP`] for a CST816S. A guess, with no sheet in hand.
pub const CHIP_ID: u8 = 0xB4;

/// The register file, `INT`, and whether `RST` holds it in reset.
///
/// A write transfer's first data byte sets `pointer`. Each later write byte, and each read byte,
/// uses `pointer` and then advances it by one, wrapping at 256. That is the burst the open
/// drivers read. The advance is inferred from that burst.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cst816 {
    mem: [u8; 256],
    pointer: u8,
    set_pointer: bool,
    in_reset: bool,
    int: IntPulse,
}

impl State for Cst816 {}

impl Cst816 {
    const fn power_on() -> Cst816 {
        let mut mem = [0; 256];
        mem[REG_CHIP] = CHIP_ID;
        mem[REG_IRQ_PULSE_WIDTH] = DEFAULT_IRQ_PULSE_WIDTH;
        Cst816 {
            mem,
            pointer: 0,
            set_pointer: false,
            in_reset: false,
            int: IntPulse::released(),
        }
    }

    /// Pulse width from `IrqPluseWidth` (`0xED`). Values outside the sheet's 1..=200 range clamp
    /// into it, since the register list does not say what 0 or values over 200 do.
    fn irq_pulse_ps(&self) -> u64 {
        u64::from(self.mem[REG_IRQ_PULSE_WIDTH].clamp(IRQ_PULSE_MIN, IRQ_PULSE_MAX))
            * IRQ_PULSE_UNIT_PS
    }

    fn put(&mut self, point: Point) {
        self.mem[REG_GESTURE] = 0;
        self.mem[REG_FINGERS] = u8::from(point.down);
        if !point.down {
            return;
        }
        self.mem[REG_X_HIGH] = ((point.x >> 8) as u8) & 0x0F;
        self.mem[REG_X_LOW] = point.x as u8;
        self.mem[REG_Y_HIGH] = ((point.y >> 8) as u8) & 0x0F;
        self.mem[REG_Y_LOW] = point.y as u8;
    }
}

impl Device for Cst816 {
    fn new(_params: &Params<'_>) -> Result<Cst816, Error> {
        Ok(Cst816::power_on())
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let at = self.int.next().filter(|&at| at <= limit)?;
        self.int.run(at);
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::new([self.int.drive()])
    }

    /// `RST` low clears the register file and releases `INT` 1 ps later.
    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        let reset = !levels.high(WATCH_RST);
        if reset && !self.in_reset {
            self.mem = Cst816::power_on().mem;
            self.pointer = 0;
            self.set_pointer = false;
            self.int.release(at);
        }
        self.in_reset = reset;
    }

    /// A `touch` sets the point registers. INT falls 1 ps later, or stays low longer when it
    /// is already low.
    fn event(&mut self, _cx: &mut Cx, at: Time, event: Event<'_>) {
        let Event::Declared {
            name: "touch",
            fields,
        } = event
        else {
            return;
        };
        let Some(point) = Point::of(fields) else {
            return;
        };
        if self.in_reset {
            return;
        }
        self.put(point);
        self.int.pulse(at, self.irq_pulse_ps());
    }
}

impl I2cTarget for Cst816 {
    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        if dir == Dir::Write {
            self.set_pointer = true;
        }
    }

    fn write(&mut self, _cx: &mut Cx, _at: Time, byte: u8) -> Ack {
        if self.set_pointer {
            self.pointer = byte;
            self.set_pointer = false;
            return Ack::Yes;
        }
        self.mem[usize::from(self.pointer)] = byte;
        self.pointer = self.pointer.wrapping_add(1);
        Ack::Yes
    }

    fn read(&mut self, _cx: &mut Cx, _at: Time) -> u8 {
        let byte = self.mem[usize::from(self.pointer)];
        self.pointer = self.pointer.wrapping_add(1);
        byte
    }
}
